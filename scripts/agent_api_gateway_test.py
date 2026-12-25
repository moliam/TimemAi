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

    def wait(self, session_id, request_id, timeout, on_replies=None):
        if self.parallel and request_id == "feishu_1" and not self.release.wait(timeout=3):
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

    def wait(self, session_id, request_id, timeout, on_replies=None):
        projection = self.projections.pop(0)
        self.cursors.append(getattr(self, "next_cursor", 0))
        fresh = scoped_replies(projection, getattr(self, "next_cursor", 0))
        if fresh and on_replies:
            on_replies(fresh, projection)
            self.next_cursor = fresh[-1]["seq"]
        if projection.get("outcome") is None and self.projections:
            # Pending without an increment: the real client loops; emulate by serving the next projection.
            return self.wait(session_id, request_id, timeout, on_replies)
        return dict(projection, replies_sent=0, scoped="replies" in projection)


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
                self.assertTrue(api.second_replied.wait(timeout=2))
                self.assertEqual(replies, [("om_2", "feishu_2")])
                self.assertEqual(api.submissions, ["feishu_1", "feishu_2"])
            finally:
                api.release.set()
        self.assertEqual(replies, [("om_2", "feishu_2"), ("om_1", "feishu_1")])
        # Redelivery of om_1 was deduplicated: exactly one reply per message, in completion order.
        self.assertEqual(keys, ["om_2:completed", "om_1:completed"])

    def test_pending_capacity_blocks_new_admission_until_a_slot_opens(self):
        api = FakeApi(True)
        gateway = Gateway(api, "agent", ["ou_owner"], {}, 5, 4000)
        at_capacity = threading.Event()
        collect = gateway.collect_replies

        def collect_replies(block=False):
            if block:
                at_capacity.set()
            collect(block)

        def wait_for_result(session_id, request_id, timeout, on_replies=None):
            if not api.release.wait(timeout=3):
                raise AssertionError("test did not release the pending requests")
            return {"outcome": "completed", "final_answer": request_id}

        api.wait = wait_for_result
        gateway.collect_replies = collect_replies
        limit = module["MAX_PENDING_REPLIES"]
        with patch.dict(Gateway.handle.__globals__, {"reply": lambda *_, markdown=False: None}), \
                ThreadPoolExecutor(limit) as pool, ThreadPoolExecutor(1) as reader:
            def consume():
                for index in range(limit + 1):
                    gateway.handle(question(index), pool)

            drained = reader.submit(consume)
            try:
                self.assertTrue(at_capacity.wait(timeout=2))
                self.assertEqual(len(api.submissions), limit)
            finally:
                api.release.set()
            drained.result(timeout=2)
        self.assertEqual(api.submissions, [f"feishu_{index}" for index in range(limit + 1)])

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
            def wait(self, session_id, request_id, timeout, on_replies=None):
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

            def wait(self, session_id, request_id, timeout, on_replies=None):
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
            def wait(self, session_id, request_id, timeout, on_replies=None):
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
            def wait(self, session_id, request_id, timeout, on_replies=None):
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
            def wait(self, session_id, request_id, timeout, on_replies=None):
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
        self.assertEqual(replies, [("om_6", "x" * 9 + "…")])


if __name__ == "__main__":
    unittest.main()
