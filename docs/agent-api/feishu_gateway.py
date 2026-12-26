#!/usr/bin/env python3
"""Feishu <-> Timem gateway: one small translator process, no business state.

Feishu side  : `lark-cli event consume im.message.receive_v1 --as bot` (official
               long connection via the local lark-cli bus) for inbound events and
               `lark-cli im +messages-reply --as bot` for replies.
Timem side   : the Agent API (`timem --agent-api`), see ../agent-api.md.

Per inbound message: allow-list the sender, map the chat to one Session, submit
with request_id = message_id (Feishu redelivery is idempotent), wait for the
matching Turn, and forward the Turn's request-scoped replies (progress and final,
each with a per-seq idempotency key) as they arrive; a Host without scoped replies
still gets the single final answer. `session_busy` becomes "try later". The model
decides what is said: once scoped replies exist the gateway adds no default text,
and silent terminal states (unanswered/cancelled) are never answered for it.

Only the Python standard library and the `lark-cli` binary are required.
"""
import argparse
from collections import OrderedDict, deque
import hashlib
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
import json
import os
import queue
import random
import re
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

MAX_SEEN = 4096
SEEN_TTL = 600
# Concurrent long waits against the Host (thread count) and the bounded FIFO of
# admitted requests whose wait has not started yet. Admission never blocks on a
# free waiter: a request reaches the Host in event order, and the waiters
# round-robin over the queue in short slices so a later request is answered as
# soon as its own reply exists, even while earlier ones are still pending.
MAX_PENDING_REPLIES = 4
MAX_WAITING_REPLIES = 32
WAIT_SLICE_SECONDS = 2.0
# A request is never waited on longer than the Host keeps its result; after
# that the pending result is delivered and the wait ends.
RESULT_RETENTION_SECONDS = 600.0
# How long the event reader waits for a full queue before ending the gateway.
EVENT_QUEUE_TIMEOUT = 30.0
# The event queue is bounded in bytes as well as in entries: at most this
# much raw event text waits unread (parsed objects are a small multiple).
MAX_EVENT_QUEUE_BYTES = 8 * 1024 * 1024
MAX_PENDING_REACTIONS = 2
REACTION_TIMEOUT = 3.0
REACTION_EMOJIS = (
    "Get", "Typing", "WAVE", "SMILE", "EatingFood", "Coffee", "BubbleTea",
    "Lemon", "CANDIEDHAWS", "StickyRiceBalls", "BEAR", "MoonRabbit", "Snowman",
    "HEADSET", "Music",
)
REACTION_WEIGHTS = (4, 4) + (1,) * (len(REACTION_EMOJIS) - 2)


class TimemApiError(Exception):
    def __init__(self, status, payload):
        super().__init__(payload.get("error", f"http_{status}"))
        self.status = status
        self.payload = payload


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


OPENER = urllib.request.build_opener(NoRedirect())
LOCAL_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())


class TimemApi:
    def __init__(self, base, token=None, managed=False):
        self.base = base.rstrip("/")
        self.token = token
        self.opener = LOCAL_OPENER if managed else OPENER

    def call(self, method, path, body=None, timeout=10.0):
        headers = {"Accept": "application/json"}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(self.base + "/api/agent/v1" + path, data=data, method=method, headers=headers)
        try:
            with self.opener.open(req, timeout=timeout) as resp:
                return resp.status, json.loads(resp.read() or b"{}")
        except urllib.error.HTTPError as e:
            try:
                payload = json.loads(e.read() or b"{}")
            except ValueError:
                payload = {}
            raise TimemApiError(e.code, payload) from None

    def submit(self, session_id, request_id, text):
        return self.call("POST", f"/sessions/{urllib.parse.quote(session_id)}/requests", {"request_id": request_id, "text": text})

    def wait(self, session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
        """Long-wait for one request, forwarding request-scoped replies as they arrive.

        Each GET carries `after_reply_seq` so the Host returns early when there is
        anything newer than the cursor or when the Turn is terminal; a pending Turn
        with no increment waits until `timeout`. `on_replies(fresh, payload)` is
        invoked for each strictly ordered batch before the call returns, so a
        caller that sends progress messages sends every one exactly once. The
        return value carries the final payload plus `replies_sent` (count), `cursor`
        (last seq sent) and `scoped` (the Host returned a `replies` field, even
        empty) for the legacy-vs-scoped decision. `max_seconds` bounds this call so
        a caller can poll many requests fairly and resume later from `cursor`.
        """
        deadline = time.monotonic() + timeout
        if max_seconds is not None:
            deadline = min(deadline, time.monotonic() + max_seconds)
        sent = 0
        while True:
            remaining = max(0.0, deadline - time.monotonic())
            chunk = int(min(remaining, 25.0) * 1000)
            _, payload = self.call(
                "GET",
                f"/sessions/{urllib.parse.quote(session_id)}/requests/{urllib.parse.quote(request_id)}"
                f"?wait_ms={chunk}&after_reply_seq={cursor}",
                timeout=30.0,
            )
            fresh = scoped_replies(payload, cursor)
            if fresh:
                if on_replies is not None:
                    on_replies(fresh, payload)
                cursor = fresh[-1]["seq"]
                sent += len(fresh)
            if payload.get("outcome") is not None or remaining <= 0:
                return dict(payload, replies_sent=sent, cursor=cursor, scoped=isinstance(payload, dict) and "replies" in payload)

    def status(self, session_id, timeout=10.0):
        return self.call("GET", f"/sessions/{urllib.parse.quote(session_id)}/status", timeout=timeout)[1]

    def outputs(self, session_id):
        return self.call("GET", f"/sessions/{urllib.parse.quote(session_id)}/outputs")[1]


def scoped_replies(payload, after_seq=0):
    """Valid scoped replies of one projection strictly after `after_seq`, in seq order.

    A reply must be a dict with an int seq > after_seq and a non-empty str text;
    `final` defaults to False. Malformed entries are ignored, never raised: the
    legacy path (no `replies` field) still works unchanged.
    """
    raw = payload.get("replies") if isinstance(payload, dict) else None
    if not isinstance(raw, list):
        return []
    fresh = {}
    for item in raw:
        if not isinstance(item, dict):
            continue
        seq, text = item.get("seq"), item.get("text")
        if isinstance(seq, bool) or not isinstance(seq, int) or seq <= after_seq:
            continue
        if not isinstance(text, str) or not text.strip():
            continue
        # One entry per seq: the first occurrence in a projection is the one sent.
        fresh.setdefault(seq, {"seq": seq, "text": text, "final": item.get("final") is True})
    return [fresh[seq] for seq in sorted(fresh)]


def wait_for_binding(api, session_id):
    """Wait only for admission, before reading or submitting any events."""
    deadline = time.monotonic() + 4.0
    while (remaining := deadline - time.monotonic()) > 0:
        try:
            api.status(session_id, timeout=min(remaining, 0.5))
            return True
        except TimemApiError as error:
            if error.status != 404:
                return False
        except (OSError, ValueError):
            return False
        time.sleep(min(max(0, deadline - time.monotonic()), 0.1))
    return False


def lark(args, stdin=None, timeout=30.0, profile=None):
    """Run one lark-cli call; returns parsed stdout JSON, raises on failure."""
    proc = subprocess.run(lark_command(profile, args), input=stdin, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, timeout=timeout)
    if proc.returncode != 0:
        raise RuntimeError("lark-cli call failed")
    result = json.loads(proc.stdout)
    if not isinstance(result, dict) or result.get("ok") is not True:
        raise RuntimeError("lark-cli did not confirm the call")
    return result


def idempotency_key(message_id, suffix):
    """Stable per (message, suffix) key within the CLI's 50-char limit.

    Short ids keep the readable `message_id:suffix` form. Long ids are replaced by
    a digest of the message id so the suffix stays intact: two different seqs of
    one long message must never collapse onto the same truncated key.
    """
    key = f"{message_id}:{suffix}"
    if len(key) <= 50:
        return key
    digest = hashlib.sha256(message_id.encode("utf-8")).hexdigest()[:16]
    return f"{digest}:{suffix}"[:50]


def reply(message_id, text, idempotency_key, in_thread=False, profile=None, *, markdown=False):
    args = ["im", "+messages-reply", "--as", "bot", "--message-id", message_id, "--markdown" if markdown else "--text", "-", "--idempotency-key", idempotency_key]
    lark(args + (["--reply-in-thread"] if in_thread else []), stdin=text, profile=profile)


def acknowledge(message_id, profile):
    """Best-effort receipt on the original message, not a text reply."""
    emoji, = random.choices(REACTION_EMOJIS, weights=REACTION_WEIGHTS)
    try:
        lark(["im", "reactions", "create", "--as", "bot", "--message-id", message_id,
              "--data", json.dumps({"reaction_type": {"emoji_type": emoji}})],
             timeout=REACTION_TIMEOUT, profile=profile)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"[gateway] receipt reaction failed: {type(error).__name__}", file=sys.stderr, flush=True)


def clip(text, limit):
    text = text.strip()
    return text if len(text) <= limit else text[: limit - 1] + "…"


def event_id(value, prefix):
    return isinstance(value, str) and re.fullmatch(prefix + r"[A-Za-z0-9_-]{1,80}", value) is not None


class Gateway:
    def __init__(self, api, session_id, allow, sender_names, wait_timeout, reply_cap, group=None, group_name=None, bot_id=None, profile=None, managed=False, bot=None):
        self.api = api
        self.session_id = session_id
        self.allow = set(allow)
        self.sender_names = sender_names
        self.group = group
        self.group_name = group_name
        self.bot_id = bot_id
        self.bot = bot
        self.profile = profile
        self.managed = managed
        self.wait_timeout = wait_timeout
        self.reply_cap = reply_cap
        self.seen = OrderedDict()
        # Waits in flight (future -> message id) and admitted requests whose
        # wait has not started (FIFO). Only the event-loop thread touches them.
        self.pending = {}
        self.waiting = deque()
        self.reacted = OrderedDict()
        self.pending_reactions = set()

    def collect_replies(self, block=False):
        """Harvest finished wait slices and hand freed waiters to queued requests.

        Only the event-loop thread touches `pending` and `waiting`; worker
        threads never do. Called after every event and on an idle tick, so a
        queued request starts waiting within one tick of a waiter freeing up,
        without waiting for a new Feishu event.
        """
        while True:
            if self.pending:
                # Blocking drain at stream end: wait for a slice to finish
                # unless another request is queued and needs the freed waiter
                # promptly; never spin with a zero timeout.
                done, _ = wait(self.pending, timeout=None if block else 0, return_when=FIRST_COMPLETED)
                for future in done:
                    entry = self.pending.pop(future)
                    message_id, job = entry
                    if future.cancelled():
                        continue
                    try:
                        finished, cursor = future.result()
                    except Exception as error:  # defensive: a slice reports its own errors
                        print(f"[gateway] wait slice failed: {type(error).__name__}", file=sys.stderr, flush=True)
                        finished, cursor = True, 0
                    if finished:
                        self.seen[message_id] = time.monotonic()
                    else:
                        # Still pending: back of the queue, so every admitted
                        # request gets its turn (round robin) and a later one
                        # is never stuck behind an earlier long wait.
                        job["cursor"] = cursor
                        self.waiting.append(job)
            self.pump()
            if not block or not self.pending:
                return

    def pump(self):
        """Start wait slices for queued requests while a waiter is free."""
        while self.waiting and len(self.pending) < MAX_PENDING_REPLIES:
            job = self.waiting.popleft()
            if job["message_id"] in self.seen:
                continue
            future = self.executor.submit(self._wait_slice, job)
            self.pending[future] = (job["message_id"], job)

    def _wait_slice(self, job):
        """One short wait for one request, run on a waiter thread.

        Returns `(finished, cursor)`. `finished` is True when the request has a
        terminal outcome, used up its own wait budget, or passed the Host's
        result retention; the caller then delivers the result text. Otherwise
        the returned cursor lets the next slice resume where this one stopped.
        """
        send_reply, scoped = job["send_reply"], job["scoped"]
        request_id = job["request_id"]
        now = time.monotonic()
        remaining = min(job["deadline"], job["admitted_at"] + RESULT_RETENTION_SECONDS) - now
        def forward(fresh, _payload):
            for item in fresh:
                send_reply(clip(item["text"], self.reply_cap), f"seq{item['seq']}", markdown=True)

        if remaining <= 0:
            # The budget is spent: one last non-blocking read still forwards
            # any reply that arrived since the last slice (the final answer
            # may have landed in the last second); scoped stays silent when
            # nothing new is there, legacy gets its pending text.
            try:
                result = self.api.wait(self.session_id, request_id, 0, on_replies=forward, cursor=job["cursor"])
            except Exception as error:
                return self._wait_error(error, send_reply, scoped), 0
            self._reply_result(result, send_reply, scoped or result.get("scoped") is True)
            return True, job["cursor"]
        try:
            result = self.api.wait(self.session_id, request_id, min(self.wait_timeout, remaining),
                                   on_replies=forward, max_seconds=WAIT_SLICE_SECONDS, cursor=job["cursor"])
        except Exception as error:
            return self._wait_error(error, send_reply, scoped), job["cursor"]
        if result.get("outcome") is not None:
            self._reply_result(result, send_reply, scoped or result.get("scoped") is True)
            return True, result.get("cursor", job["cursor"])
        return False, result.get("cursor", job["cursor"])

    def _wait_error(self, error, send_reply, scoped):
        """A wait failed. Scoped: the model owns the voice, log only. Legacy:
        reply with the error text when the reply itself works."""
        if scoped:
            # The Host may revoke the binding mid-wait (404/409) or drop the
            # connection; never send a fixed "something went wrong" for it.
            print(f"[gateway] scoped request wait failed: {type(error).__name__}", file=sys.stderr, flush=True)
            return True
        return self._report_error(error, send_reply)

    def schedule_reaction(self, message_id, now, executor):
        self.pending_reactions = {future for future in self.pending_reactions if not future.done()}
        while self.reacted and next(iter(self.reacted.values())) + SEEN_TTL <= now:
            self.reacted.popitem(last=False)
        if (message_id in self.reacted or len(self.reacted) >= MAX_SEEN
                or len(self.pending_reactions) >= MAX_PENDING_REACTIONS):
            return
        self.pending_reactions.add(executor.submit(acknowledge, message_id, self.profile))
        self.reacted[message_id] = now

    def handle(self, event, executor, reaction_executor=None):
        # The executor that runs wait slices; the event loop passes the same
        # pool on every event (tests and main agree), so keep it in sync here.
        if executor is not None:
            self.executor = executor
        if not isinstance(event, dict) or (
            event.get("type"), event.get("message_type")
        ) != ("im.message.receive_v1", "text"):
            return
        if self.managed and (event.get("sender_type") != "user" or event.get("chat_type") != "p2p"):
            return
        message_id = event.get("message_id") or event.get("id")
        sender = event.get("sender_id")
        content = event.get("content")
        if not isinstance(sender, str) or sender not in self.allow:
            return
        if not event_id(message_id, "om_") or not isinstance(content, str):
            return
        chat_type, chat_id = event.get("chat_type"), event.get("chat_id")
        if self.group:
            if chat_type != "group" or chat_id != self.group or event.get("sender_type") != "user":
                return
            mentions = event.get("mentions")
            if not isinstance(mentions, list):
                return
            bot_mentions = [m for m in mentions if isinstance(m, dict) and m.get("id") == self.bot_id]
            if not bot_mentions:
                return
            for mention in bot_mentions:
                key = mention.get("key")
                if isinstance(key, str) and re.fullmatch(r"@_user_[0-9]+", key):
                    content = re.sub(re.escape(key) + r"(?![0-9])", "", content)
        elif chat_type != "p2p":
            return
        text = content.strip()
        if not text:
            return
        thread = event.get("thread_id")
        thread = thread if event_id(thread, "omt_") else None
        root = event.get("root_id")
        root = root if event_id(root, "om_") else None
        parent = event.get("reply_to")
        parent = parent if event_id(parent, "om_") else None
        source = {
            "platform": "feishu",
            "bot": self.bot,
            "sender": {"open_id": sender, "name": self.sender_names.get(sender),
                       "type": event.get("sender_type") if event.get("sender_type") in ("user", "app", "bot") else None},
            "conversation": {"type": chat_type, "id": chat_id if event_id(chat_id, "oc_") else None,
                             "group_id": self.group, "group_name": self.group_name},
            "message": {"id": message_id, "thread_id": thread, "root_id": root, "parent_id": parent},
        }
        source = "飞书请求来源: " + json.dumps(source, ensure_ascii=False)

        def send_reply(body, suffix, *, markdown=False):
            reply(message_id, body, idempotency_key(message_id, suffix), bool(thread or root), self.profile, markdown=markdown)
        self.collect_replies()
        now = time.monotonic()
        while self.seen and next(iter(self.seen.values())) + SEEN_TTL <= now:
            self.seen.popitem(last=False)
        if message_id in self.seen or message_id in {m for m, _ in self.pending.values()} or any(j["message_id"] == message_id for j in self.waiting):
            return
        if len(self.seen) + len(self.pending) + len(self.waiting) >= MAX_SEEN:
            print("[gateway] dedup capacity reached; skipping message", file=sys.stderr, flush=True)
            return
        if reaction_executor is not None and text not in ("/status", "/outputs"):
            self.schedule_reaction(message_id, now, reaction_executor)
        try:
            if text == "/status":
                st = self.api.status(self.session_id)
                busy = st.get("busy")
                state = "忙碌" if busy is True else "空闲" if busy is False else "未知"
                send_reply(f"Agent {self.session_id}：{state}", "status")
            elif text == "/outputs":
                if self.group or self.managed:
                    scope = "群聊" if self.group else "此连接"
                    send_reply(f"{scope}不提供 /outputs；请查看原消息下的回复。", "outputs-disabled")
                else:
                    out = self.api.outputs(self.session_id)
                    body = out.get("final_answer") or out.get("partial_output")
                    send_reply(clip(body or "(暂无输出)", self.reply_cap), "outputs", markdown=bool(body))
            else:
                # Backpressure is decided before admission: when every waiter is
                # busy and the bounded wait queue is full, this message is
                # refused outright instead of reaching the Host and waiting
                # without bound for a reply slot.
                if len(self.waiting) >= MAX_WAITING_REPLIES:
                    print("[gateway] wait capacity reached; refusing message", file=sys.stderr, flush=True)
                    send_reply("⏳ 正在处理太多请求，请稍后再试。", "busy")
                    self.seen[message_id] = time.monotonic()
                    return
                request_id = "feishu_" + message_id.removeprefix("om_")
                _, admission = self.api.submit(self.session_id, request_id, f"{source}\n\n{text}")
                # A capable Host announces scoped replies at admission: the gateway then
                # stays silent beyond what the Turn says, even before the first reply.
                scoped = admission.get("scoped") is True
                if admission.get("parallel_waits") is True:
                    # Admitted in event order, never held back by earlier
                    # waits. The bounded wait queue is the only backpressure:
                    # when it is full the request is refused before it reaches
                    # the Host (see below), never queued without bound.
                    self.waiting.append({
                        "message_id": message_id, "request_id": request_id, "send_reply": send_reply,
                        "scoped": scoped, "cursor": 0, "deadline": now + self.wait_timeout, "admitted_at": now,
                    })
                    self.pump()
                    return
                if not self._wait_and_reply(request_id, send_reply, scoped):
                    return
        except Exception as error:
            if not self._report_error(error, send_reply):
                return
        self.seen[message_id] = time.monotonic()

    def _report_error(self, error, send_reply):
        if isinstance(error, TimemApiError):
            try:
                if str(error) == "session_busy":
                    send_reply("⏳ 正在处理上一条，请稍后再试。", "busy")
                else:
                    send_reply(f"⚠️ Timem 拒绝了请求（HTTP {error.status}）。", "err")
                return True
            except Exception as reply_error:
                error = reply_error
        print(f"[gateway] message handling failed: {type(error).__name__}", file=sys.stderr, flush=True)
        return False

    def _wait_and_reply(self, request_id, send_reply, scoped=False):
        # Progress and final messages that the Turn scoped to this request are
        # forwarded one by one, each with a stable idempotency key per seq so a
        # redelivery never duplicates a message. Remaining legacy semantics live
        # in _reply_result, which decides whether anything more should be said.
        def forward(fresh, _payload):
            for item in fresh:
                send_reply(clip(item["text"], self.reply_cap), f"seq{item['seq']}", markdown=True)
        try:
            result = self.api.wait(self.session_id, request_id, self.wait_timeout, on_replies=forward)
            self._reply_result(result, send_reply, scoped or result.get("scoped") is True)
            return True
        except Exception as error:
            if scoped:
                # The Host may revoke the binding mid-wait (404/409) or drop the connection.
                # For an admitted scoped request the model owns the voice: log, never
                # send a fixed "something went wrong" on its behalf. Legacy requests keep
                # their error reply.
                print(f"[gateway] scoped request wait failed: {type(error).__name__}", file=sys.stderr, flush=True)
                return True
            return self._report_error(error, send_reply)

    def _reply_result(self, result, send_reply, scoped=False):
        outcome = result.get("outcome")
        if outcome is None:
            # Scoped replies are the model's voice: no fixed "still working" receipt on top.
            if scoped:
                return
            body = (result.get("partial_output") or "").strip()
            hint = "⏳ 还在处理中，请在 Timem 查看结果。" if self.group or self.managed else "⏳ 还在处理中，稍后发送 `/outputs` 查看结果。"
            send_reply(clip(hint + (("\n\n" + body) if body else ""), self.reply_cap), "pending", markdown=bool(body))
            return
        if scoped:
            # The model decided what to say, per message; any terminal state
            # (completed, unanswered, cancelled, ...) adds no default text.
            return
        if outcome == "completed":
            answer = result.get("final_answer") or result.get("partial_output")
            send_reply(clip(answer or "(完成，无文本回答)", self.reply_cap), outcome, markdown=bool(answer))
            return
        if outcome == "unanswered":
            answer = "这条请求未收到答复。"
        elif outcome == "cancelled":
            answer = "⛔ 已取消。"
        elif outcome == "interrupted":
            answer = "⛔ 会话曾中断（Timem 重启），请重新提问。"
        else:
            answer = f"⚠️ 未完成（{outcome}）：{clip(result.get('partial_output') or result.get('stop_reason') or '', self.reply_cap)}"
        send_reply(clip(answer, self.reply_cap), outcome)


def lark_command(profile, args):
    # Same lookup as the Host: a configured absolute path first (desktop
    # launches often inherit a PATH without the package manager's bin), else
    # `lark-cli` from PATH.
    return [os.environ.get("TIMEM_FEISHU_CLI_PATH") or "lark-cli", *(["--profile", profile] if profile else []), *args]


def consume(args, profile, managed):
    proc = subprocess.Popen(lark_command(profile, ["event", "consume", "im.message.receive_v1", "--as", "bot", *args]),
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    ready = threading.Event()

    def drain_stderr():
        while line := proc.stderr.readline(8193):
            if len(line) > 8192 or not line.endswith(b"\n"):
                proc.terminate()
                break
            if managed:
                if not ready.is_set() and re.fullmatch(rb"\[event\] ready event_key=im\.message\.receive_v1(?: [^\r\n]*)?", line.rstrip(b"\r\n")):
                    print('{"version":1,"status":"ready"}', flush=True)
                    ready.set()
            else:
                print(line.decode(errors="replace").rstrip()[:500], file=sys.stderr, flush=True)

    threading.Thread(target=drain_stderr, daemon=True).start()
    return proc, ready


def bot_identity(app_id, open_id, name):
    if not event_id(app_id, "cli_") or not event_id(open_id, "ou_") or not isinstance(name, str):
        raise ValueError("invalid Feishu bot identity")
    name = name.strip()
    if not 1 <= len(name) <= 128 or not name.isprintable():
        raise ValueError("invalid Feishu bot name")
    return {"app_id": app_id, "open_id": open_id, "name": name}


def discover_bot(profile):
    # `whoami` is unwrapped CLI JSON; the bot-info API uses the usual envelope.
    proc = subprocess.run(lark_command(profile, ["whoami", "--as", "bot"]), check=True,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5)
    who = json.loads(proc.stdout)
    if not isinstance(who, dict) or who.get("identity") != "bot" or who.get("available") is not True or who.get("brand") != "feishu":
        raise ValueError("Feishu bot identity unavailable")
    if profile is not None and who.get("profile") != profile:
        raise ValueError("Feishu bot profile mismatch")
    profile = who.get("profile")
    if not isinstance(profile, str) or not 1 <= len(profile) <= 256 or not profile.isprintable():
        raise ValueError("Feishu bot profile unavailable")
    info = lark(["api", "GET", "/open-apis/bot/v3/info", "--as", "bot"], timeout=5, profile=profile)
    data = info.get("data")
    if info.get("identity") != "bot" or not isinstance(data, dict):
        raise ValueError("invalid Feishu bot info response")
    return profile, bot_identity(who.get("appId"), data.get("open_id"), data.get("app_name"))


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", default=os.environ.get("TIMEM_BASE", "http://127.0.0.1:13764"))
    p.add_argument("--token")
    p.add_argument("--profile", help="exact lark-cli profile")
    p.add_argument("--managed", action="store_true", help=argparse.SUPPRESS)
    p.add_argument("--binding-app-id", help=argparse.SUPPRESS)
    p.add_argument("--binding-bot-open-id", help=argparse.SUPPRESS)
    p.add_argument("--binding-bot-name", help=argparse.SUPPRESS)
    p.add_argument("--session", required=True, help="Timem Session id the chat talks to")
    p.add_argument("--allow", action="append", default=[], help="Feishu open_id allowed to talk (repeatable); env FEISHU_ALLOW (comma)")
    p.add_argument("--allowed-only", action="store_true",
                   help="use only explicit allow entries and token, ignoring gateway environment overrides")
    p.add_argument("--sender-name", action="append", default=[], metavar="OPEN_ID=NAME",
                   help="display label for an already allowed sender (repeatable)")
    p.add_argument("--group", metavar="CHAT_ID", help="enable group-only mode for one allowed oc_ chat")
    p.add_argument("--group-name", help="optional display label for the configured group")
    p.add_argument("--bot-open-id", help="ou_ ID of the bot to require in structured group mentions")
    p.add_argument("--wait", type=float, default=300.0, help="seconds to wait for an answer before replying 'still working'")
    p.add_argument("--reply-cap", type=int, default=4000, help="max characters per Feishu reply")
    p.add_argument("--lark-consume-arg", action="append", default=[], help="extra args for `lark-cli event consume` (e.g. --max-events 1)")
    a = p.parse_args(argv)
    if any(arg.split("=", 1)[0] in ("--profile", "--as") for arg in a.lark_consume_arg):
        p.error("--lark-consume-arg cannot change the verified Feishu profile or bot identity")
    allow = set(a.allow)
    if not a.allowed_only:
        allow.update(filter(None, os.environ.get("FEISHU_ALLOW", "").split(",")))
    token = a.token if a.allowed_only else a.token or os.environ.get("TIMEM_TOKEN")
    if a.managed:
        if not a.allowed_only or not a.profile or a.token or a.group or a.lark_consume_arg or len(allow) != 1:
            p.error("invalid managed gateway arguments")
        if not re.fullmatch(r"http://127\.0\.0\.1:[0-9]{1,5}", a.base):
            p.error("managed gateway requires an explicit loopback origin")
        frame = sys.stdin.buffer.readline(1026)
        if not re.fullmatch(rb"[!-~]{1,1024}\n", frame) or sys.stdin.buffer.read(1):
            p.error("invalid managed gateway authorization")
        token = frame[:-1].decode("ascii")
    if not allow or any(not event_id(value, "ou_") for value in allow):
        p.error("provide a valid allowed human ou_ ID via --allow")
    if a.group:
        if not event_id(a.group, "oc_") or not event_id(a.bot_open_id, "ou_"):
            p.error("--group needs an oc_ chat ID and --bot-open-id needs the bot's ou_ ID")
        if a.group_name is not None and not (1 <= len(a.group_name.strip()) <= 64 and a.group_name.isprintable()):
            p.error("--group-name must be a printable name of 1–64 characters")
    elif a.group_name is not None or a.bot_open_id is not None:
        p.error("--group-name and --bot-open-id require --group")
    sender_names = {}
    for mapping in a.sender_name:
        sender, sep, name = mapping.partition("=")
        name = name.strip()
        if not sep or sender not in allow or not 1 <= len(name) <= 128 or not name.isprintable():
            p.error("--sender-name requires an allowed OPEN_ID and a printable name of 1–128 characters")
        if sender in sender_names:
            p.error("--sender-name may be set only once per sender")
        sender_names[sender] = name
    try:
        if a.managed:
            bot = bot_identity(a.binding_app_id, a.binding_bot_open_id, a.binding_bot_name)
        else:
            if any(value is not None for value in (a.binding_app_id, a.binding_bot_open_id, a.binding_bot_name)):
                p.error("binding identity arguments require a managed gateway")
            a.profile, bot = discover_bot(a.profile)
        if a.bot_open_id is not None and a.bot_open_id != bot["open_id"]:
            p.error("--bot-open-id does not match the selected Feishu bot")
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
        p.error("could not verify Feishu bot name and open_id for the selected profile")
    gateway = Gateway(TimemApi(a.base, token, a.managed), a.session, allow, sender_names, a.wait, a.reply_cap, a.group,
                      a.group_name.strip() if a.group_name else None, a.bot_open_id, a.profile, a.managed, bot)
    if not a.managed:
        print(f"[gateway] feishu -> timem {a.base} session={a.session} allow={len(allow)}", flush=True)
    proc, ready = consume(a.lark_consume_arg, a.profile, a.managed)
    try:
        if a.managed and (not ready.wait(timeout=11.0) or not wait_for_binding(gateway.api, a.session)):
            return 1
        # Bounded in entries AND in raw bytes: the reader stops reading while
        # the queue holds MAX_SEEN events or MAX_EVENT_QUEUE_BYTES of raw
        # line bytes, so the parsed objects in memory have a hard ceiling.
        # The byte count is the exact length of each raw line as read (never
        # a re-serialization, which differs per encoding and spacing), kept
        # under one lock because the reader adds and the loop subtracts. A
        # queue that stays full for EVENT_QUEUE_TIMEOUT means the Host is not
        # draining: the reader stops, and the loop first handles every event
        # already queued (nothing accepted is abandoned), then the gateway
        # exits with a diagnostic.
        events = queue.Queue(maxsize=MAX_SEEN)
        bytes_lock = threading.Lock()
        queued_bytes = [0]
        oversized = []
        stalled = []
        def read_events():
            # Lines larger than the cap end the gateway exactly as before.
            while True:
                line = proc.stdout.readline(262145)
                if not line:
                    return
                if len(line) > 262144 or not line.endswith(b"\n"):
                    oversized.append(line)
                    return
                stripped = line.strip()
                if stripped:
                    raw_len = len(stripped)
                    try:
                        event = json.loads(stripped)
                    except (ValueError, UnicodeError):
                        continue
                    # Reserve the bytes under the lock first, then wait for
                    # entry room: the consumer subtracts what it takes, so
                    # a reservation that is added after the put could already
                    # have been subtracted. On failure the reservation is
                    # rolled back.
                    deadline = time.monotonic() + EVENT_QUEUE_TIMEOUT
                    reserved = False
                    try:
                        while True:
                            with bytes_lock:
                                if queued_bytes[0] + raw_len <= MAX_EVENT_QUEUE_BYTES:
                                    queued_bytes[0] += raw_len
                                    reserved = True
                            if reserved:
                                break
                            remaining = deadline - time.monotonic()
                            if remaining <= 0:
                                raise queue.Full
                            time.sleep(min(0.05, remaining))
                        events.put((event, raw_len), timeout=max(0.0, deadline - time.monotonic()))
                    except queue.Full:
                        if reserved:
                            with bytes_lock:
                                queued_bytes[0] -= raw_len
                        stalled.append(stripped)
                        print("[gateway] event queue full; stopping the gateway", file=sys.stderr, flush=True)
                        return
        reader = threading.Thread(target=read_events, daemon=True)
        reader.start()
        with ThreadPoolExecutor(max_workers=MAX_PENDING_REPLIES) as executor, \
                ThreadPoolExecutor(max_workers=MAX_PENDING_REACTIONS) as reaction_executor:
            gateway.executor = executor
            while True:
                try:
                    event, raw_len = events.get(timeout=0.2)
                except queue.Empty:
                    if oversized or stalled:
                        break
                    # Idle tick: hand queued waits to freed waiters so a reply
                    # is delivered without waiting for the next Feishu event.
                    gateway.collect_replies()
                    if not reader.is_alive() and events.empty():
                        break
                    continue
                with bytes_lock:
                    queued_bytes[0] -= raw_len
                gateway.handle(event, executor, reaction_executor)
            # Everything that was queued has been handled (a stall or an
            # oversized line stops the reader, never the handling of what it
            # had already accepted); in-flight waits finish their slice.
            gateway.collect_replies(block=True)
        if oversized or stalled:
            print("[gateway] event stream stopped: " + ("oversized line" if oversized else "queue stalled"), file=sys.stderr, flush=True)
            return 1
        return proc.wait()
    except KeyboardInterrupt:
        return 130
    finally:
        if proc.poll() is None:
            proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    if sys.version_info < (3, 9):
        sys.exit("Python 3.9 or later is required to run the Feishu gateway.")
    sys.exit(main())
