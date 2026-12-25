#!/usr/bin/env python3
"""Mock `lark-cli` for the agent-api smoke: emits Feishu events, records replies.

Emits one NDJSON event per line of the file $LARK_MOCK_EVENTS on `event consume`;
records `im +messages-reply` calls (one JSON per line) into $LARK_MOCK_REPLIES.
"""
import json
import os
import select
import sys
import time

args = sys.argv[1:]
profile = None
name = os.environ.get("LARK_MOCK_PROFILE", "smoke-profile")
app_id = "cli_smoke"
owner = "ou_owner"
if args[:1] == ["--profile"]:
    profile = args[1]
    args = args[2:]
    if profile != name:
        sys.exit(2)

def emit(value):
    print(json.dumps(value), flush=True)

if args == ["profile", "list"]:
    emit([{"name": name, "appId": app_id, "user": "Mock Owner", "tokenStatus": "valid"}])
    sys.exit(0)
if args == ["whoami", "--as", "bot"]:
    emit({"profile": name, "appId": app_id, "brand": "feishu", "identity": "bot", "available": True})
    sys.exit(0)
if profile and args == ["api", "GET", "/open-apis/bot/v3/info", "--as", "bot"]:
    emit({"ok": True, "identity": "bot", "data": {"app_name": "Mock Bot", "open_id": "ou_bot"}})
    sys.exit(0)
if profile and args == ["whoami", "--as", "user"]:
    emit({"profile": name, "appId": app_id, "brand": "feishu", "identity": "user",
          "available": True, "onBehalfOf": {"openId": owner, "userName": "Mock Owner"}})
    sys.exit(0)
if profile and args == ["auth", "status", "--json"]:
    emit({"appId": app_id, "identities": {"user": {"available": True, "openId": owner},
                                          "bot": {"available": True}}})
    sys.exit(0)
if profile and args == ["event", "status", "--json", "--current"]:
    count = os.environ.get("LARK_MOCK_ACTIVE_CONSUMERS")
    row = ({"status": "not_running", "running": False} if count is None
           else {"running": True, "active_consumers": int(count)})
    emit({"apps": [{"app_id": app_id, **row}]})
    sys.exit(0)
if profile and args == ["event", "consume", "im.message.receive_v1", "--as", "bot", "--dry-run"]:
    emit({"ok": True, "dry_run": True, "data": {"decision": {
        "status": "ready", "event_key": "im.message.receive_v1", "identity": "bot"}}})
    sys.exit(0)
if args[:2] == ["event", "consume"]:
    sys.stderr.write("[event] ready event_key=im.message.receive_v1\n")
    sys.stderr.flush()
    if profile and "LARK_MOCK_EVENTS" not in os.environ:
        stop = os.environ.get("LARK_MOCK_MANAGED_STOP")
        if stop:
            with open(stop + ".pid", "w") as pid_file:
                print(os.getppid(), file=pid_file)
        events = os.environ.get("LARK_MOCK_MANAGED_EVENTS")
        if events:
            with open(events) as source:
                for line in source:
                    if line.strip():
                        emit(json.loads(line))
        else:
            for message_id, sender, chat, sender_type, content in [
                ("om_managed_stranger", "ou_stranger", "p2p", "user", "ignored"),
                ("om_managed_group", owner, "group", "user", "ignored"),
                ("om_managed_app", owner, "p2p", "app", "ignored"),
                ("om_managed_owner", owner, "p2p", "user", "hello from managed feishu"),
                ("om_managed_outputs", owner, "p2p", "user", "/outputs"),
            ]:
                emit(dict(type="im.message.receive_v1", message_type="text", message_id=message_id,
                          sender_id=sender, chat_type=chat, chat_id="oc_managed", sender_type=sender_type, content=content))
        # Remain alive until the test's stop marker or the Host terminates us.
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline and not (stop and os.path.exists(stop)):
            if select.select([sys.stdin], [], [], 0.05)[0] and not os.read(sys.stdin.fileno(), 1):
                break
        sys.exit(0)
    limit = int(args[args.index("--max-events") + 1]) if "--max-events" in args else 0
    sent = 0
    with open(os.environ["LARK_MOCK_EVENTS"]) as f:
        for line in f:
            if line.strip():
                sys.stdout.write(json.dumps(json.loads(line)) + "\n")
                sys.stdout.flush()
                sent += 1
                if limit and sent >= limit:
                    sys.exit(0)
    sys.exit(0)
if args[:3] == ["im", "reactions", "create"]:
    assert args[args.index("--as") + 1] == "bot"
    rec = {"message_id": args[args.index("--message-id") + 1], "profile": profile,
           "emoji": json.loads(args[args.index("--data") + 1])["reaction_type"]["emoji_type"]}
    with open(os.environ["LARK_MOCK_REPLIES"] + ".reactions", "a") as f:
        f.write(json.dumps(rec) + "\n")
    print(json.dumps({"ok": True}))
    sys.exit(0)
if args[:2] == ["im", "+messages-reply"]:
    message_id = args[args.index("--message-id") + 1]
    flag = "--text" if message_id in {"om_status", "om_group_outputs", "om_managed_outputs"} else "--markdown"
    assert [a for a in args if a in ("--text", "--markdown")] == [flag]
    assert args[args.index(flag) + 1] == "-"
    rec = {"message_id": message_id, "text": sys.stdin.read(), "key": args[args.index("--idempotency-key") + 1]}
    if profile:
        rec["profile"] = profile
    rec["in_thread"] = "--reply-in-thread" in args
    with open(os.environ["LARK_MOCK_REPLIES"], "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print(json.dumps({"ok": True, "data": {"message_id": "om_reply_" + rec["key"][-8:]}}))
    sys.exit(0)
print(json.dumps({"ok": True}))
