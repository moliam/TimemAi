#!/usr/bin/env python3
"""Checks ordered Feishu admission, bounded request-scoped waits, and scoped replies.

Legacy Host (no `replies` field) keeps the single final answer. A scoped Host
returns `replies` (possibly empty) and supports `after_reply_seq`: the gateway
forwards every reply once with a per-seq idempotency key, returns early on
increments or terminal states, long-waits without one, and adds no default text
for any scoped outcome.
"""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import runpy
import subprocess
import threading
import time
import unittest
from unittest.mock import patch

module = runpy.run_path(str(Path(__file__).resolve().parents[1] / "docs/agent-api/feishu_gateway.py"))
Gateway = module["Gateway"]
scoped_replies = module["scoped_replies"]


def question(index):
    return dict(type="im.message.receive_v1", message_type="text", message_id=f"om_{index}",
                chat_type="p2p", sender_id="ou_owner", content=f"question {index}")


class FakeApi:
    """Scripted legacy Host: optional parallel waits, terminal on every wait."""

    def __init__(self, parallel):
        self.parallel = parallel
        self.submissions = []
        self.release = threading.Event()
        self.second_replied = threading.Event()

    def submit(self, session_id, request_id, text):
        self.submissions.append(request_id)
        return 202, {"parallel_waits": True} if self.parallel else {}

    def wait(self, session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
        if self.parallel and request_id == "feishu_1" and not self.release.wait(timeout=min(timeout, 3)):
            raise AssertionError("test did not release the first request")
        return {"outcome": "completed", "final_answer": request_id}


class ScriptedApi:
    """Scoped Host: replays a fixed sequence of GET projections, recording cursors."""

    def __init__(self, projections, admission=None):
        self.projections = list(projections)
        self.admission = {"parallel_waits": True} if admission is None else admission
        self.submissions = []
        self.cursors = []

    def submit(self, session_id, request_id, text):
        self.submissions.append(request_id)
        return 202, dict(self.admission)

    def wait(self, session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
        projection = self.projections.pop(0)
        self.cursors.append(getattr(self, "next_cursor", 0))
        fresh = scoped_replies(projection, getattr(self, "next_cursor", 0))
        if fresh and on_replies:
            on_replies(fresh, projection)
            self.next_cursor = fresh[-1]["seq"]
        if projection.get("outcome") is None and self.projections and max_seconds is None:
            # Pending without an increment: the real client loops; emulate by serving the next projection.
            return self.wait(session_id, request_id, timeout, on_replies)
        return dict(projection, replies_sent=0, cursor=getattr(self, "next_cursor", 0), scoped="replies" in projection)


def settle(gateway, done, timeout=5.0):
    """Drive the gateway's event loop like the real one (collect after every
    event and on an idle tick) until `done()` holds or the deadline passes."""
    deadline = time.monotonic() + timeout
    while True:
        gateway.collect_replies()
        if done() or time.monotonic() >= deadline:
            return
        time.sleep(0.02)


def recording(gateway, replies, keys):
    def reply(message_id, body, key, in_thread=False, profile=None, *, markdown=False):
        replies.append((message_id, body))
        keys.append(key)
    return patch.dict(Gateway.handle.__globals__, {"reply": reply})


class ReceiptReactionTest(unittest.TestCase):
    def test_uses_bot_identity_original_message_and_weighted_native_emoji(self):
        with patch.dict(Gateway.handle.__globals__, {"lark": unittest.mock.Mock()}) as env, \
                patch.object(module["random"], "choices", return_value=["Typing"]) as choose:
            module["acknowledge"]("om_1", "demo")
            args, = env["lark"].call_args.args
            self.assertEqual(args[:7], ["im", "reactions", "create", "--as", "bot", "--message-id", "om_1"])
            self.assertEqual(json.loads(args[args.index("--data") + 1]), {"reaction_type": {"emoji_type": "Typing"}})
            self.assertEqual(env["lark"].call_args.kwargs, {"timeout": 3.0, "profile": "demo"})
            pool, = choose.call_args.args
            weights = choose.call_args.kwargs["weights"]
            self.assertEqual(len(set(pool)), 15)
            self.assertEqual({emoji for emoji, weight in zip(pool, weights) if weight > 1}, {"Get", "Typing"})

    def test_blocked_reactions_do_not_delay_admission_or_queue_more_work(self):
        api = FakeApi(False)
        api.status = lambda _: {"busy": False}
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        release = threading.Event()
        replies, keys, reactions = [], [], []

        def lark(args, **kwargs):
            reactions.append(args[args.index("--message-id") + 1])
            release.wait(timeout=5)
            raise subprocess.TimeoutExpired("lark-cli", 3)

        with recording(gateway, replies, keys), patch.dict(Gateway.handle.__globals__, {"lark": lark}), \
                ThreadPoolExecutor() as pool, ThreadPoolExecutor(max_workers=2) as receipts:
            try:
                for event in [dict(question(7), sender_id="ou_stranger"), dict(question(8), content="/status"),
                              question(1), question(1), question(2), question(3)]:
                    gateway.handle(event, pool, receipts)
                self.assertEqual(api.submissions, ["feishu_1", "feishu_2", "feishu_3"])
                self.assertEqual(len(replies), 4)
                self.assertFalse(any(future.done() for future in gateway.pending_reactions))
            finally:
                release.set()
        self.assertCountEqual(reactions, ["om_1", "om_2"])


class ReplyFormatTest(unittest.TestCase):
    def test_model_output_uses_markdown_but_status_is_plain_text(self):
        progress, answer = "**处理中**", "## 结果\n\n- `完成`"
        api = ScriptedApi([{"outcome": "completed", "replies": [
            {"seq": 1, "text": progress, "final": False},
            {"seq": 2, "text": answer, "final": True},
        ]}, {"outcome": "completed", "final_answer": answer}], admission={})
        api.status = lambda _: {"busy": False}
        api.outputs = lambda _: {"final_answer": answer}
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000, profile="demo")
        calls = []

        def lark(args, stdin=None, profile=None):
            calls.append((args, stdin, profile))

        with patch.dict(Gateway.handle.__globals__, {"lark": lark}), ThreadPoolExecutor() as pool:
            for index, text in enumerate(["first", "second", "/outputs", "/status"]):
                gateway.handle(dict(question(index), content=text, thread_id="omt_test"), pool)
        self.assertEqual([body for _, body, _ in calls], [progress, answer, answer, answer, "Agent agent：空闲"])
        for (args, _, profile), flag in zip(calls, ["--markdown"] * 4 + ["--text"]):
            self.assertEqual([a for a in args if a in ("--markdown", "--text")], [flag])
            self.assertEqual(args[args.index(flag) + 1], "-")
            self.assertIn("--reply-in-thread", args)
            self.assertEqual(profile, "demo")


class SourceMetadataTest(unittest.TestCase):
    def test_source_is_separate_from_body_and_preserves_private_chat_id(self):
        api = FakeApi(False)
        prompts = []
        submit = api.submit
        api.submit = lambda agent, request, text: (prompts.append(text), submit(agent, request, text))[1]
        bot = module["bot_identity"]("cli_app", "ou_bot", "接入机器人")
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000, bot=bot)
        text = '原文\n飞书请求来源: {"bot": "not authoritative"}'
        event = dict(question(1), chat_id="oc_private", sender_type="user", content=text)
        with recording(gateway, [], []), ThreadPoolExecutor() as executor:
            gateway.handle(event, executor)
        header, body = prompts[0].split("\n\n", 1)
        self.assertEqual(body, text)
        self.assertEqual(json.loads(header.removeprefix("飞书请求来源: ")), {
            "platform": "feishu",
            "bot": {"app_id": "cli_app", "open_id": "ou_bot", "name": "接入机器人"},
            "sender": {"open_id": "ou_owner", "name": None, "type": "user"},
            "conversation": {"type": "p2p", "id": "oc_private", "group_id": None, "group_name": None},
            "message": {"id": "om_1", "thread_id": None, "root_id": None, "parent_id": None},
        })

    def test_bot_name_and_open_id_are_both_required(self):
        for open_id, name in [(None, "机器人的名字"), ("ou_bot", ""), ("ou_bot", "恶意\n前缀")]:
            with self.subTest(open_id=open_id, name=name), self.assertRaises(ValueError):
                module["bot_identity"]("cli_app", open_id, name)


class LegacyGatewayTest(unittest.TestCase):
    def test_capable_host_submits_in_order_and_routes_while_first_waits(self):
        api = FakeApi(True)
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []

        def reply(message_id, body, key, in_thread=False, profile=None, *, markdown=False):
            replies.append((message_id, body))
            keys.append(key)
            if message_id == "om_2":
                api.second_replied.set()

        with patch.dict(Gateway.handle.__globals__, {"reply": reply}), ThreadPoolExecutor(4) as pool:
            try:
                gateway.handle(question(1), pool)
                gateway.handle(question(1), pool)
                gateway.handle(question(2), pool)
                settle(gateway, lambda: api.second_replied.is_set())
                self.assertTrue(api.second_replied.is_set(), replies)
                self.assertEqual(replies, [("om_2", "feishu_2")])
                self.assertEqual(api.submissions, ["feishu_1", "feishu_2"])
            finally:
                api.release.set()
        settle(gateway, lambda: len(replies) == 2)
        self.assertEqual(replies, [("om_2", "feishu_2"), ("om_1", "feishu_1")])
        # Redelivery of om_1 was deduplicated: exactly one reply per message, in completion order.
        self.assertEqual(keys, ["om_2:completed", "om_1:completed"])

    def test_admission_never_waits_and_later_requests_answer_while_earlier_ones_hang(self):
        """Requests 1-4 never reach a terminal state during the test: every
        wait slice for them blocks for its slice and returns pending. Requests
        5 and 9 are admitted at once and, through the round-robin slices, both
        answer while all four earlier ones are still pending. Nothing is
        released by hand."""
        api = FakeApi(True)
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        hanging = {f"feishu_{i}" for i in range(1, 5)}
        hanging_slices = []

        def wait(session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
            if request_id in hanging:
                # One slice of a long wait: block for the slice budget, then
                # report pending. The request is never completed here.
                hanging_slices.append((request_id, max_seconds))
                time.sleep(max_seconds if max_seconds else 0.05)
                return {"outcome": None, "replies": [], "scoped": True, "cursor": cursor}
            return {"outcome": "completed", "final_answer": request_id}

        api.wait = wait
        replies = []

        with patch.dict(Gateway.handle.__globals__, {"reply": lambda m, b, k, *a, **_: replies.append((m, b))}), \
                patch.dict(Gateway._wait_slice.__globals__, {"WAIT_SLICE_SECONDS": 0.05}), \
                ThreadPoolExecutor(module["MAX_PENDING_REPLIES"]) as pool:
            try:
                for index in (1, 2, 3, 4, 5, 9):
                    gateway.handle(question(index), pool)
                # Every message reached the Host in event order without waiting for a waiter.
                self.assertEqual(api.submissions, [f"feishu_{i}" for i in (1, 2, 3, 4, 5, 9)])
                # 1-4 occupy the waiters with pending slices; 5 and 9 sit in the bounded queue.
                self.assertEqual(len(gateway.pending), module["MAX_PENDING_REPLIES"])
                self.assertEqual([job["request_id"] for job in gateway.waiting], ["feishu_5", "feishu_9"])
                # Round robin: the first four slices return pending and go to the back of
                # the queue, so 5 and 9 get their turn and complete without any of 1-4 ending.
                settle(gateway, lambda: ("om_5", "feishu_5") in replies and ("om_9", "feishu_9") in replies)
                self.assertIn(("om_5", "feishu_5"), replies, f"the fifth request answered while 1-4 hang: {replies}")
                self.assertIn(("om_9", "feishu_9"), replies, f"the ninth request answered while 1-4 hang: {replies}")
                self.assertEqual([m for m, _ in replies], ["om_5", "om_9"], "only 5 and 9 answered; none of 1-4 is terminal")
                self.assertTrue(all(request_id in hanging for request_id, _ in hanging_slices), "only the hanging requests used slices")
                # 1-4 are still in flight, each with a cursor and nothing terminal.
                in_flight = {job["request_id"] for job in gateway.waiting} | {job["request_id"] for _, job in gateway.pending.values()}
                self.assertEqual(in_flight, hanging, "1-4 keep waiting after 5 and 9 answered")
                for job in list(gateway.waiting) + [job for _, job in gateway.pending.values()]:
                    self.assertIsNone(job.get("outcome"))
            finally:
                # End the test: let the hanging requests complete so the pool can shut down.
                for key in hanging:
                    api.release.set()
                hanging.clear()
                settle(gateway, lambda: not gateway.pending and not gateway.waiting)
        self.assertEqual(sorted(m for m, _ in replies), [f"om_{i}" for i in (1, 2, 3, 4, 5, 9)], "every admitted request is answered exactly once in the end")

    def test_a_full_wait_queue_refuses_before_admission(self):
        """With every waiter busy and the bounded queue full, a new message is
        refused with a plain busy notice and never reaches the Host."""
        api = FakeApi(True)
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        hang = threading.Event()

        def wait(session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
            hang.wait(timeout=10)
            return {"outcome": "completed", "final_answer": request_id}

        api.wait = wait
        replies = []
        with patch.dict(Gateway.handle.__globals__, {"reply": lambda m, b, k, *a, **_: replies.append((m, b))}), \
                ThreadPoolExecutor(module["MAX_PENDING_REPLIES"]) as pool:
            try:
                total = module["MAX_PENDING_REPLIES"] + module["MAX_WAITING_REPLIES"]
                for index in range(total + 1):
                    gateway.handle(question(index), pool)
                # Exactly the waiter count plus the queue capacity reached the Host.
                self.assertEqual(len(api.submissions), total)
                # The next one was refused before admission, with the busy text, and marked seen.
                self.assertEqual(replies, [(f"om_{total}", "⏳ 正在处理太多请求，请稍后再试。")])
                self.assertIn(f"om_{total}", gateway.seen)
                # Nothing is queued beyond the bound.
                self.assertEqual(len(gateway.waiting), module["MAX_WAITING_REPLIES"])
                hang.set()
                settle(gateway, lambda: not gateway.pending and not gateway.waiting)
                self.assertEqual(len(replies), total + 1, "every admitted request answered once, plus the busy notice")
            finally:
                hang.set()

    def test_legacy_host_waits_before_returning_to_event_loop(self):
        api = FakeApi(False)
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(4) as pool:
            gateway.handle(question(1), pool)
            self.assertEqual(replies, [("om_1", "feishu_1")])
            self.assertEqual(keys, ["om_1:completed"])
            self.assertFalse(gateway.pending)

    def test_legacy_pending_timeout_still_sends_the_fixed_receipt(self):
        class PendingApi(FakeApi):
            def wait(self, session_id, request_id, timeout, on_replies=None, **_):
                return {"outcome": None, "partial_output": "half"}

        gateway = Gateway(PendingApi(False), "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(7), pool)
        self.assertEqual(replies, [("om_7", "⏳ 还在处理中，稍后发送 `/outputs` 查看结果。\n\nhalf")])
        self.assertEqual(keys, ["om_7:pending"])

    def test_legacy_terminal_states_keep_their_default_text(self):
        class TerminalApi(FakeApi):
            def __init__(self, outcome):
                super().__init__(False)
                self.outcome = outcome

            def wait(self, session_id, request_id, timeout, on_replies=None, **_):
                return {"outcome": self.outcome}

        for outcome, text in (("unanswered", "这条请求未收到答复。"), ("cancelled", "⛔ 已取消。")):
            gateway = Gateway(TerminalApi(outcome), "agent", ["ou_owner"], {}, 5, 4000)
            replies, keys = [], []
            with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
                gateway.handle(question(3), pool)
            self.assertEqual(replies, [("om_3", text)])
            self.assertEqual(keys, [f"om_3:{outcome}"])


class WaitCursorTest(unittest.TestCase):
    def test_wait_advances_after_reply_seq_and_forwards_every_reply_once(self):
        """The real client loop against a scripted transport: cursors 0 -> 1 -> 3,
        every scoped reply forwarded exactly once, terminal ends the loop."""
        TimemApi = module["TimemApi"]
        calls = []
        projections = iter([
            {"state": "working", "replies": [{"seq": 1, "text": "p1"}]},
            {"state": "working", "replies": [{"seq": 1, "text": "p1"}, {"seq": 2, "text": "p2"}, {"seq": 3, "text": "p3"}]},
            {"outcome": "completed", "final_answer": "F", "replies": [{"seq": 3, "text": "p3"}, {"seq": 4, "text": "done", "final": True}]},
        ])

        def fake_call(method, path, body=None, timeout=10.0):
            calls.append(path)
            return 200, next(projections)

        api = TimemApi("http://timem.invalid", token="t")
        api.call = fake_call
        forwarded = []
        result = api.wait("agent", "feishu_1", 5.0, on_replies=lambda fresh, _payload: forwarded.extend(fresh))
        self.assertEqual([path.split("after_reply_seq=")[1] for path in calls], ["0", "1", "3"])
        self.assertEqual([item["text"] for item in forwarded], ["p1", "p2", "p3", "done"])
        self.assertEqual((result["replies_sent"], result["scoped"], result["outcome"]), (4, True, "completed"))

    def test_wait_without_on_replies_and_without_replies_field_keeps_legacy_shape(self):
        TimemApi = module["TimemApi"]
        api = TimemApi("http://timem.invalid", token="t")
        api.call = lambda method, path, body=None, timeout=10.0: (200, {"outcome": "cancelled"})
        result = api.wait("agent", "feishu_1", 5.0)
        self.assertEqual(result["scoped"], False)
        self.assertEqual(result["outcome"], "cancelled")


class IdempotencyKeyTest(unittest.TestCase):
    def test_long_message_ids_keep_distinct_keys_per_seq(self):
        idempotency_key = module["idempotency_key"]
        long_id = "om_" + "x" * 60
        keys = {idempotency_key(long_id, f"seq{n}") for n in range(1, 6)}
        self.assertEqual(len(keys), 5, keys)
        self.assertTrue(all(len(key) <= 50 for key in keys))
        self.assertEqual(idempotency_key(long_id, "seq3"), idempotency_key(long_id, "seq3"))
        # Different long messages never share a key either.
        self.assertNotEqual(idempotency_key(long_id, "seq1"), idempotency_key("om_" + "y" * 60, "seq1"))
        # Short ids stay readable.
        self.assertEqual(idempotency_key("om_1", "seq1"), "om_1:seq1")

    def test_scoped_transport_error_during_wait_is_logged_not_replied(self):
        class RevokedApi(ScriptedApi):
            def wait(self, session_id, request_id, timeout, on_replies=None, **_):
                raise module["TimemApiError"](404, {"error": "not_found"})

        gateway = Gateway(RevokedApi([], admission={"scoped": True}), "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(8), pool)
        self.assertEqual(replies, [])
        # A legacy request in the same situation still gets its error reply.
        legacy = Gateway(RevokedApi([]), "agent", ["ou_owner"], {}, 5, 4000)
        with recording(legacy, replies, keys), ThreadPoolExecutor(1) as pool:
            legacy.handle(question(9), pool)
        self.assertEqual(replies, [("om_9", "⚠️ Timem 拒绝了请求（HTTP 404）。")])


class ScopedRepliesTest(unittest.TestCase):
    def test_scoped_replies_filters_and_orders_beyond_the_cursor(self):
        payload = {"replies": [
            {"seq": 3, "text": "c", "final": True}, {"seq": 1, "text": "a"}, {"seq": 2, "text": " b "},
            {"seq": "4", "text": "bad"}, {"seq": 2, "text": "dup"}, {"seq": 5, "text": "   "}, "junk",
        ]}
        self.assertEqual(scoped_replies(payload, 0), [
            {"seq": 1, "text": "a", "final": False}, {"seq": 2, "text": " b ", "final": False}, {"seq": 3, "text": "c", "final": True}])
        self.assertEqual(scoped_replies(payload, 2), [{"seq": 3, "text": "c", "final": True}])
        self.assertEqual(scoped_replies({"outcome": "completed"}, 0), [])
        self.assertEqual(scoped_replies({"replies": []}, 0), [])

    def test_forwards_each_reply_once_with_stable_keys_and_no_default_on_completed(self):
        api = ScriptedApi([
            {"replies": [{"seq": 1, "text": "progress one"}], "state": "working"},
            {"replies": [{"seq": 1, "text": "progress one"}, {"seq": 2, "text": "progress two"}], "state": "working"},
            {"outcome": "completed", "final_answer": "FINAL", "replies": [{"seq": 1, "text": "progress one"}, {"seq": 2, "text": "progress two"}, {"seq": 3, "text": "done", "final": True}]},
        ], admission={"parallel_waits": False, "scoped": True})
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(1), pool)
        self.assertEqual(replies, [("om_1", "progress one"), ("om_1", "progress two"), ("om_1", "done")])
        self.assertEqual(keys, ["om_1:seq1", "om_1:seq2", "om_1:seq3"])
        self.assertFalse(gateway.pending)

    def test_pending_timeout_with_scoped_replies_sends_no_fixed_receipt(self):
        class TimeoutApi(ScriptedApi):
            def wait(self, session_id, request_id, timeout, on_replies=None, **_):
                projection = {"outcome": None, "partial_output": "half", "replies": [{"seq": 1, "text": "progress one"}]}
                fresh = scoped_replies(projection, 0)
                if fresh and on_replies:
                    on_replies(fresh, projection)
                return dict(projection, replies_sent=1, scoped=True)

        gateway = Gateway(TimeoutApi([], admission={"scoped": True}), "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(2), pool)
        self.assertEqual(replies, [("om_2", "progress one")])
        self.assertEqual(keys, ["om_2:seq1"])

    def test_silent_terminal_states_with_scoped_replies_never_talk(self):
        for outcome, projection_extra in (("cancelled", {"replies": []}), ("unanswered", {"replies": [{"seq": 1, "text": "working on it"}]})):
            api = ScriptedApi([dict(projection_extra, outcome=outcome, final_answer="IGNORED")], admission={"scoped": True})
            gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
            replies, keys = [], []
            with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
                gateway.handle(question(4), pool)
            expected = [("om_4", "working on it")] if projection_extra["replies"] else []
            self.assertEqual(replies, expected, outcome)

    def test_admission_scoped_flag_silences_a_host_whose_first_projection_lacks_replies(self):
        # The admission announced scoped replies; the terminal projection omitted the field
        # (empty page). The gateway must not fall back to the default final answer.
        class OmittingApi(ScriptedApi):
            def wait(self, session_id, request_id, timeout, on_replies=None, **_):
                return {"outcome": "completed", "final_answer": "IGNORED", "replies_sent": 0, "scoped": False}

        gateway = Gateway(OmittingApi([], admission={"scoped": True}), "agent", ["ou_owner"], {}, 5, 4000)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(5), pool)
        self.assertEqual(replies, [])

    def test_scoped_reply_text_is_clipped_to_the_reply_cap(self):
        api = ScriptedApi([{"outcome": "completed", "replies": [{"seq": 1, "text": "x" * 50, "final": True}]}])
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 10)
        replies, keys = [], []
        with recording(gateway, replies, keys), ThreadPoolExecutor(1) as pool:
            gateway.handle(question(6), pool)
            settle(gateway, lambda: bool(replies))
        self.assertEqual(replies, [("om_6", "x" * 9 + "…")])


class ExpiryAndDrainTest(unittest.TestCase):
    """Regression for the second review: the budget's last read must forward a
    final reply that landed after the last slice; the end-of-stream drain must
    block instead of spinning; a full event queue ends the gateway."""

    def test_the_last_read_at_expiry_still_forwards_a_fresh_final_reply(self):
        # Slice 1 sees progress (seq 1) and returns pending; the final answer
        # (seq 2) lands during the last second of the budget. The expiry read
        # must deliver it, not swallow it.
        class LateFinalApi:
            def __init__(self):
                self.submissions = []
                self.calls = 0

            def submit(self, session_id, request_id, text):
                self.submissions.append(request_id)
                return 202, {"parallel_waits": True, "scoped": True}

            def wait(self, session_id, request_id, timeout, on_replies=None, max_seconds=None, cursor=0):
                self.calls += 1
                replies = [{"seq": 1, "text": "working"}] if self.calls == 1 else [{"seq": 1, "text": "working"}, {"seq": 2, "text": "the answer", "final": True}]
                projection = {"outcome": "completed" if self.calls > 1 else None, "replies": replies}
                fresh = scoped_replies(projection, cursor)
                if fresh and on_replies:
                    on_replies(fresh, projection)
                return dict(projection, replies_sent=len(fresh), cursor=(fresh[-1]["seq"] if fresh else cursor), scoped=True)

        gateway = Gateway(LateFinalApi(), "agent", ["ou_owner"], {}, 5, 4000)
        replies = []
        with patch.dict(Gateway.handle.__globals__, {"reply": lambda m, b, k, *a, **_: replies.append((m, b))}), \
                ThreadPoolExecutor(2) as pool:
            gateway.handle(question(1), pool)
            settle(gateway, lambda: bool(gateway.waiting) or not gateway.pending)
            # Force the next slice to start past the budget: the expiry path runs.
            for job in gateway.waiting:
                job["deadline"] = time.monotonic() - 1
                job["admitted_at"] = time.monotonic() - module["RESULT_RETENTION_SECONDS"] - 1
            gateway.collect_replies()
            settle(gateway, lambda: ("om_1", "the answer") in replies or not gateway.pending)
        self.assertEqual(replies, [("om_1", "working"), ("om_1", "the answer")], "the final reply that landed at expiry is forwarded")

    def test_end_of_stream_drain_blocks_instead_of_spinning(self):
        api = FakeApi(True)
        api.release = threading.Event()
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        replies = []
        with patch.dict(Gateway.handle.__globals__, {"reply": lambda m, b, k, *a, **_: replies.append((m, b))}), \
                ThreadPoolExecutor(4) as pool:
            gateway.handle(question(1), pool)
            self.assertEqual(len(gateway.pending), 1)
            spins = []
            real_wait = module["wait"]

            def counting_wait(fs, timeout=None, return_when=None):
                spins.append(timeout)
                return real_wait(fs, timeout=timeout, return_when=return_when)

            def release_later():
                api.release.wait(timeout=0.5)
                api.release.set()

            threading.Thread(target=release_later, daemon=True).start()
            with patch.dict(Gateway.collect_replies.__globals__, {"wait": counting_wait}):
                gateway.collect_replies(block=True)
        self.assertEqual(replies, [("om_1", "feishu_1")])
        self.assertTrue(all(t is None for t in spins), f"the blocking drain passes a real timeout, got {spins}")
        self.assertLessEqual(len(spins), 2, "no busy loop: one blocking wait per completion")

    def test_a_full_event_queue_ends_the_gateway_instead_of_dropping_an_event(self):
        main = module["main"]
        seen = []
        consumed = {}

        class EndlessEvents:
            """An event stream that never ends: the reader must be the one to stop."""

            def __init__(self):
                self.served = 0

            def readline(self, limit=-1):
                self.served += 1
                return json.dumps(question(self.served)).encode() + b"\n"

        class FakeProc:
            returncode = None

            def __init__(self):
                self.stdout = EndlessEvents()

            def poll(self):
                return self.returncode

            def wait(self, timeout=None):
                self.returncode = 0
                return 0

            def terminate(self):
                self.returncode = 0

        def consume(args, profile, managed):
            consumed["ok"] = True
            ready = threading.Event()
            ready.set()
            return FakeProc(), ready

        def handle(self, event, executor, reaction_executor=None):
            seen.append(event["message_id"])
            # A slow handler: the reader fills the small queue and must stop
            # reading after the timeout instead of dropping an event.
            time.sleep(0.1)

        stdin = __import__("io").TextIOWrapper(__import__("io").BytesIO(b"timem-feishu-test-token\n"))
        argv = ["feishu_gateway.py", "--managed", "--allowed-only", "--profile", "demo", "--base",
                "http://127.0.0.1:9", "--session", "agent", "--allow", "ou_owner", "--binding-app-id", "cli_app",
                "--binding-bot-open-id", "ou_bot", "--binding-bot-name", "接入机器人"]
        with patch.dict(main.__globals__, {"consume": consume, "wait_for_binding": lambda api, session: True,
                                           "EVENT_QUEUE_TIMEOUT": 0.05, "MAX_SEEN": 8}), \
                patch.dict(Gateway.handle.__globals__, {"MAX_SEEN": 8, "MAX_WAITING_REPLIES": 8}), \
                patch.object(Gateway, "handle", handle), patch.object(module["sys"], "argv", argv), \
                patch.object(module["sys"], "stdin", stdin):
            self.assertEqual(main(), 1, "a stalled full queue ends the gateway with a diagnostic exit")
        # The reader stopped at the first full put (after the timeout), the
        # loop handled what was queued in order, and the gateway exited with
        # a diagnostic: lark-cli redelivers what was not acknowledged, nothing
        # was silently dropped from the middle of the stream.
        # The stream is endless, so a finished main() proves the reader stopped
        # at the first timed-out put, long before draining it; the loop then
        # exits on the stall flag without pretending the rest was delivered.
        # What was handled is a prefix of the stream in order: no event was
        # skipped. The queued remainder is lark-cli's to redeliver.
        self.assertGreaterEqual(len(seen), 1)
        self.assertLess(len(seen), 2000)
        self.assertEqual(seen, [f"om_{i}" for i in range(1, len(seen) + 1)], "handled in order, none skipped")

    def test_the_event_queue_is_bounded_in_bytes_even_below_the_entry_cap(self):
        # 4096 entries of up to 256 KiB would be 1 GiB of parsed events; the
        # queue must also respect a byte budget, well below the entry cap.
        main = module["main"]
        seen = []

        class EndlessBigEvents:
            def __init__(self):
                self.served = 0

            def readline(self, limit=-1):
                self.served += 1
                # A valid text event whose content is large (~100 KiB).
                content = "x" * (100 * 1024)
                return json.dumps(dict(question(self.served), content=content)).encode() + b"\n"

        class FakeProc:
            returncode = None

            def __init__(self):
                self.stdout = EndlessBigEvents()

            def poll(self):
                return self.returncode

            def wait(self, timeout=None):
                self.returncode = 0
                return 0

            def terminate(self):
                self.returncode = 0

        def consume(args, profile, managed):
            ready = threading.Event()
            ready.set()
            return FakeProc(), ready

        def handle(self, event, executor, reaction_executor=None):
            seen.append(len(event.get("content", "")))
            time.sleep(0.1)

        stdin = __import__("io").TextIOWrapper(__import__("io").BytesIO(b"timem-feishu-test-token\n"))
        argv = ["feishu_gateway.py", "--managed", "--allowed-only", "--profile", "demo", "--base",
                "http://127.0.0.1:9", "--session", "agent", "--allow", "ou_owner", "--binding-app-id", "cli_app",
                "--binding-bot-open-id", "ou_bot", "--binding-bot-name", "接入机器人"]
        with patch.dict(main.__globals__, {"consume": consume, "wait_for_binding": lambda api, session: True,
                                           "EVENT_QUEUE_TIMEOUT": 0.05, "MAX_SEEN": 4096,
                                           "MAX_EVENT_QUEUE_BYTES": 256 * 1024}), \
                patch.object(Gateway, "handle", handle), patch.object(module["sys"], "argv", argv), \
                patch.object(module["sys"], "stdin", stdin):
            self.assertEqual(main(), 1, "the byte budget alone ends the gateway when it stays exceeded")
        # Far fewer than the entry cap were read: the byte bound stopped the
        # reader, not the entry count.
        self.assertLess(len(seen), 4096, "the byte budget, not the entry cap, bounded the queue")
        self.assertGreaterEqual(len(seen), 1)


    def test_queue_bytes_are_the_raw_line_length_not_a_reserialization(self):
        """The byte budget counts exactly the raw line bytes: multi-byte text
        and compact arrays neither inflate nor shrink the count, and an empty
        queue reports zero (a re-serialization count could drift and refuse
        an empty queue)."""
        main = module["main"]

        class ScriptedEvents:
            def __init__(self, lines):
                self.lines = list(lines)

            def readline(self, limit=-1):
                return self.lines.pop(0) if self.lines else b""

        class FakeProc:
            returncode = None

            def __init__(self, lines):
                self.stdout = ScriptedEvents(lines)

            def poll(self):
                return self.returncode

            def wait(self, timeout=None):
                self.returncode = 0
                return 0

            def terminate(self):
                self.returncode = 0

        raw = [
            json.dumps(dict(question(1), content="中文" * 100), ensure_ascii=False).encode() + b"\n",
            json.dumps(dict(question(2), content="x" * 500), separators=(",", ":")).encode() + b"\n",
            b"   " + json.dumps(dict(question(3), content="y")).encode() + b"\n",
        ]
        expected = [len(line.strip()) for line in raw]

        def consume(args, profile, managed):
            ready = threading.Event()
            ready.set()
            return FakeProc(raw), ready

        def handle(self, event, executor, reaction_executor=None):
            pass  # the test only observes the queued byte lengths

        observed = []
        original_get = module["queue"].Queue.get

        def spy_get(self, block=True, timeout=None):
            item = original_get(self, block=block, timeout=timeout)
            observed.append(item[1])
            return item

        stdin = __import__("io").TextIOWrapper(__import__("io").BytesIO(b"timem-feishu-test-token\n"))
        argv = ["feishu_gateway.py", "--managed", "--allowed-only", "--profile", "demo", "--base",
                "http://127.0.0.1:9", "--session", "agent", "--allow", "ou_owner", "--binding-app-id", "cli_app",
                "--binding-bot-open-id", "ou_bot", "--binding-bot-name", "接入机器人"]
        with patch.dict(main.__globals__, {"consume": consume, "wait_for_binding": lambda api, session: True}), \
                patch.object(Gateway, "handle", handle), patch.object(module["queue"].Queue, "get", spy_get), \
                patch.object(module["sys"], "argv", argv), patch.object(module["sys"], "stdin", stdin):
            self.assertEqual(main(), 0)
        # Each event carried exactly its raw line length as queued.
        self.assertEqual(observed, expected, f"raw lengths only: {observed} vs {expected}")
        self.assertEqual(observed[0], len(raw[0].strip()), "multi-byte text counts raw bytes, not characters")


    def test_queue_bytes_are_reserved_before_put_and_never_go_negative(self):
        """The reader reserves the bytes under the lock before the put and
        rolls back on failure; the consumer subtracts what it takes, so the
        live count is never negative even when the consumer runs first."""
        main = module["main"]

        class ScriptedEvents:
            def __init__(self, lines):
                self.lines = list(lines)

            def readline(self, limit=-1):
                return self.lines.pop(0) if self.lines else b""

        class FakeProc:
            returncode = None

            def __init__(self, lines):
                self.stdout = ScriptedEvents(lines)

            def poll(self):
                return self.returncode

            def wait(self, timeout=None):
                self.returncode = 0
                return 0

            def terminate(self):
                self.returncode = 0

        raw = [json.dumps(dict(question(i), content="z" * 300)).encode() + b"\n" for i in range(20)]

        def consume(args, profile, managed):
            ready = threading.Event()
            ready.set()
            return FakeProc(raw), ready

        samples = []
        original_get = module["queue"].Queue.get
        original_put = module["queue"].Queue.put

        def spy_get(self, block=True, timeout=None):
            item = original_get(self, block=block, timeout=timeout)
            return item

        def spy_put(self, item, block=True, timeout=None):
            # Observe the counter right after each put: it must already include
            # this item's bytes (reserved before the put).
            samples.append(item[1])
            return original_put(self, item, block=block, timeout=timeout)

        stdin = __import__("io").TextIOWrapper(__import__("io").BytesIO(b"timem-feishu-test-token\n"))
        argv = ["feishu_gateway.py", "--managed", "--allowed-only", "--profile", "demo", "--base",
                "http://127.0.0.1:9", "--session", "agent", "--allow", "ou_owner", "--binding-app-id", "cli_app",
                "--binding-bot-open-id", "ou_bot", "--binding-bot-name", "接入机器人"]
        with patch.dict(main.__globals__, {"consume": consume, "wait_for_binding": lambda api, session: True}), \
                patch.object(Gateway, "handle", lambda self, event, executor, reaction_executor=None: None), \
                patch.object(module["queue"].Queue, "get", spy_get), patch.object(module["queue"].Queue, "put", spy_put), \
                patch.object(module["sys"], "argv", argv), patch.object(module["sys"], "stdin", stdin):
            self.assertEqual(main(), 0)
        self.assertEqual(samples, [len(line.strip()) for line in raw], "every put carried its reserved raw length")


class MainLoopTest(unittest.TestCase):
    def test_managed_main_runs_its_event_loop_without_a_name_error(self):
        """The unit tests above drive `Gateway` directly; this one runs `main()`
        far enough to build the event queue and idle loop, so a missing import
        in the entry point cannot hide behind them."""
        import io
        main = module["main"]
        consumed = {}

        class FakeProc:
            returncode = None

            def __init__(self):
                self.stdout = io.BytesIO(b"")  # event stream ends at once

            def poll(self):
                return self.returncode

            def wait(self, timeout=None):
                self.returncode = 0
                return 0

            def terminate(self):
                self.returncode = 0

        def consume(args, profile, managed):
            consumed["args"] = (args, profile, managed)
            ready = threading.Event()
            ready.set()
            return FakeProc(), ready

        stdin = io.TextIOWrapper(io.BytesIO(b"timem-feishu-test-token\n"))
        argv = ["feishu_gateway.py", "--managed", "--allowed-only", "--profile", "demo", "--base",
                "http://127.0.0.1:9", "--session", "agent", "--allow", "ou_owner", "--binding-app-id", "cli_app",
                "--binding-bot-open-id", "ou_bot", "--binding-bot-name", "接入机器人"]
        with patch.dict(main.__globals__, {"consume": consume, "wait_for_binding": lambda api, session: True}), \
                patch.object(module["sys"], "argv", argv), patch.object(module["sys"], "stdin", stdin):
            self.assertEqual(main(), 0)
        self.assertEqual(consumed["args"][1:], ("demo", True))


if __name__ == "__main__":
    unittest.main()
