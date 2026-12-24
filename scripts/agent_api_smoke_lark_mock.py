#!/usr/bin/env python3
"""Mock `lark-cli` for the agent-api smoke: emits Feishu events, records replies.

Emits one NDJSON event per line of the file $LARK_MOCK_EVENTS on `event consume`;
records `im +messages-reply` calls (one JSON per line) into $LARK_MOCK_REPLIES.
"""
import json
import os
import sys

args = sys.argv[1:]
if args[:2] == ["event", "consume"]:
    sys.stderr.write("[event] ready event_key=im.message.receive_v1\n")
    sys.stderr.flush()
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
if args[:2] == ["im", "+messages-reply"]:
    assert args[args.index("--text") + 1] == "-"
    rec = {"message_id": args[args.index("--message-id") + 1], "text": sys.stdin.read(), "key": args[args.index("--idempotency-key") + 1]}
    with open(os.environ["LARK_MOCK_REPLIES"], "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print(json.dumps({"ok": True, "data": {"message_id": "om_reply_" + rec["key"][-8:]}}))
    sys.exit(0)
print(json.dumps({"ok": True}))
