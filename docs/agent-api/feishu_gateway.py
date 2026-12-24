#!/usr/bin/env python3
"""Feishu <-> Timem gateway: one small translator process, no business state.

Feishu side  : `lark-cli event consume im.message.receive_v1 --as bot` (official
               long connection via the local lark-cli bus) for inbound events and
               `lark-cli im +messages-reply --as bot` for replies.
Timem side   : the Agent API (`timem --agent-api`), see ../agent-api.md.

Per inbound message: allow-list the sender, map the chat to one Session, submit
with request_id = message_id (Feishu redelivery is idempotent), wait for the
matching Turn, reply with its final answer. `session_busy` becomes "try later".

Only the Python standard library and the `lark-cli` binary are required.
"""
import argparse
from collections import OrderedDict
import json
import os
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

MAX_SEEN = 4096
SEEN_TTL = 600


class TimemApiError(Exception):
    def __init__(self, status, payload):
        super().__init__(payload.get("error", f"http_{status}"))
        self.status = status
        self.payload = payload


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


OPENER = urllib.request.build_opener(NoRedirect())


class TimemApi:
    def __init__(self, base, token=None):
        self.base = base.rstrip("/")
        self.token = token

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
            with OPENER.open(req, timeout=timeout) as resp:
                return resp.status, json.loads(resp.read() or b"{}")
        except urllib.error.HTTPError as e:
            try:
                payload = json.loads(e.read() or b"{}")
            except ValueError:
                payload = {}
            raise TimemApiError(e.code, payload) from None

    def submit(self, session_id, request_id, text):
        return self.call("POST", f"/sessions/{urllib.parse.quote(session_id)}/requests", {"request_id": request_id, "text": text})

    def wait(self, session_id, request_id, timeout):
        deadline = time.monotonic() + timeout
        while True:
            remaining = max(0.0, deadline - time.monotonic())
            chunk = int(min(remaining, 25.0) * 1000)
            _, payload = self.call(
                "GET",
                f"/sessions/{urllib.parse.quote(session_id)}/requests/{urllib.parse.quote(request_id)}?wait_ms={chunk}",
                timeout=30.0,
            )
            if payload.get("outcome") or remaining <= 0:
                return payload

    def status(self, session_id):
        return self.call("GET", f"/sessions/{urllib.parse.quote(session_id)}/status")[1]

    def outputs(self, session_id):
        return self.call("GET", f"/sessions/{urllib.parse.quote(session_id)}/outputs")[1]


def lark(args, stdin=None, timeout=30.0):
    """Run one lark-cli call; returns parsed stdout JSON, raises on failure."""
    proc = subprocess.run(["lark-cli", *args], input=stdin, capture_output=True, text=True, timeout=timeout)
    if proc.returncode != 0:
        raise RuntimeError(f"lark-cli {' '.join(args[:3])} failed rc={proc.returncode}: {proc.stderr.strip()[:400]}")
    result = json.loads(proc.stdout)
    if not isinstance(result, dict) or result.get("ok") is not True:
        raise RuntimeError("lark-cli did not confirm the reply")
    return result


def reply(message_id, text, idempotency_key):
    # --idempotency-key <= 50 chars; message ids are short enough.
    lark(["im", "+messages-reply", "--as", "bot", "--message-id", message_id, "--text", "-", "--idempotency-key", idempotency_key[:50]], stdin=text)


def clip(text, limit):
    text = text.strip()
    return text if len(text) <= limit else text[: limit - 1] + "…"


class Gateway:
    def __init__(self, api, session_id, allow, sender_names, wait_timeout, reply_cap):
        self.api = api
        self.session_id = session_id
        self.allow = set(allow)
        self.sender_names = sender_names
        self.wait_timeout = wait_timeout
        self.reply_cap = reply_cap
        self.seen = OrderedDict()

    def handle(self, event):
        if not isinstance(event, dict) or (
            event.get("type"), event.get("chat_type"), event.get("message_type")
        ) != ("im.message.receive_v1", "p2p", "text"):
            return
        message_id = event.get("message_id") or event.get("id")
        sender = event.get("sender_id")
        content = event.get("content")
        if not isinstance(sender, str) or sender not in self.allow:
            return
        if not isinstance(message_id, str) or not message_id.startswith("om_"):
            return
        if not isinstance(content, str) or not (text := content.strip()):
            return
        now = time.monotonic()
        while self.seen and next(iter(self.seen.values())) + SEEN_TTL <= now:
            self.seen.popitem(last=False)
        if message_id in self.seen:
            return
        if len(self.seen) >= MAX_SEEN:
            print("[gateway] dedup capacity reached; skipping message", file=sys.stderr, flush=True)
            return
        try:
            try:
                self._answer(message_id, sender, text)
            except TimemApiError as e:
                if str(e) == "session_busy":
                    reply(message_id, "⏳ 正在处理上一条，请稍后再试。", message_id + ":busy")
                else:
                    reply(message_id, f"⚠️ Timem 拒绝了请求（HTTP {e.status}）。", message_id + ":err")
        except Exception as e:
            print(f"[gateway] message handling failed: {type(e).__name__}", file=sys.stderr, flush=True)
        else:
            self.seen[message_id] = time.monotonic()

    def _answer(self, message_id, sender, text):
        if text == "/status":
            st = self.api.status(self.session_id)
            busy = st.get("busy")
            state = "忙碌" if busy is True else "空闲" if busy is False else "未知"
            reply(message_id, f"Agent {self.session_id}：{state}", message_id + ":status")
            return
        if text == "/outputs":
            out = self.api.outputs(self.session_id)
            body = out.get("final_answer") or out.get("partial_output") or "(暂无输出)"
            reply(message_id, clip(body, self.reply_cap), message_id + ":outputs")
            return
        request_id = "feishu_" + message_id.removeprefix("om_")
        sender_label = self.sender_names.get(sender, sender)
        status, payload = self.api.submit(self.session_id, request_id, f"[飞书私聊 · {sender_label}]\n\n{text}")
        if status == 200 and payload.get("duplicate"):
            print(f"[gateway] duplicate {request_id} -> turn {payload.get('turn_id')}", flush=True)
        result = self.api.wait(self.session_id, request_id, self.wait_timeout)
        outcome = result.get("outcome")
        if outcome is None:
            body = (result.get("partial_output") or "").strip()
            reply(message_id, clip("⏳ 还在处理中，稍后发送 `/outputs` 查看结果。" + (("\n\n" + body) if body else ""), self.reply_cap), message_id + ":pending")
            return
        if outcome == "completed":
            answer = result.get("final_answer") or result.get("partial_output") or "(完成，无文本回答)"
        elif outcome == "cancelled":
            answer = "⛔ 已取消。"
        elif outcome == "interrupted":
            answer = "⛔ 会话曾中断（Timem 重启），请重新提问。"
        else:
            answer = f"⚠️ 未完成（{outcome}）：{clip(result.get('partial_output') or result.get('stop_reason') or '', self.reply_cap)}"
        reply(message_id, clip(answer, self.reply_cap), message_id + ":" + outcome)


def consume(args):
    """Spawn the long-connection consumer; yield parsed NDJSON events."""
    proc = subprocess.Popen(["lark-cli", "event", "consume", "im.message.receive_v1", "--as", "bot", *args],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    def drain_stderr():
        for line in proc.stderr:
            print(line.rstrip()[:500], file=sys.stderr, flush=True)

    threading.Thread(target=drain_stderr, daemon=True).start()
    return proc


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", default=os.environ.get("TIMEM_BASE", "http://127.0.0.1:13764"))
    p.add_argument("--token", default=os.environ.get("TIMEM_TOKEN"))
    p.add_argument("--session", required=True, help="Timem Session id the chat talks to")
    p.add_argument("--allow", action="append", default=[], help="Feishu open_id allowed to talk (repeatable); env FEISHU_ALLOW (comma)")
    p.add_argument("--sender-name", action="append", default=[], metavar="OPEN_ID=NAME",
                   help="display label for an already allowed sender (repeatable)")
    p.add_argument("--wait", type=float, default=300.0, help="seconds to wait for an answer before replying 'still working'")
    p.add_argument("--reply-cap", type=int, default=4000, help="max characters per Feishu reply")
    p.add_argument("--lark-consume-arg", action="append", default=[], help="extra args for `lark-cli event consume` (e.g. --max-events 1)")
    a = p.parse_args(argv)
    allow = set(a.allow) | {x for x in os.environ.get("FEISHU_ALLOW", "").split(",") if x}
    if not allow:
        sys.exit("refusing to start without --allow <open_id>: anyone could drive the Session")
    sender_names = {}
    for mapping in a.sender_name:
        sender, sep, name = mapping.partition("=")
        name = name.strip()
        if not sep or sender not in allow or not 1 <= len(name) <= 64 or not name.isprintable():
            p.error("--sender-name requires an allowed OPEN_ID and a printable name of 1–64 characters")
        if sender in sender_names:
            p.error("--sender-name may be set only once per sender")
        sender_names[sender] = name
    gateway = Gateway(TimemApi(a.base, a.token), a.session, allow, sender_names, a.wait, a.reply_cap)
    print(f"[gateway] feishu -> timem {a.base} session={a.session} allow={len(allow)}", flush=True)
    proc = consume(a.lark_consume_arg)
    try:
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                event = json.loads(line)
            except ValueError:
                continue
            gateway.handle(event)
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
    sys.exit(main())
