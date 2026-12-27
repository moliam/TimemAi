#!/usr/bin/env python3
"""Mock `lark-cli` for the agent-api smoke: emits Feishu events, records replies.

Emits one NDJSON event per line of the file $LARK_MOCK_EVENTS on `event consume`;
records `im +messages-reply` calls (one JSON per line) into $LARK_MOCK_REPLIES.

Attachments follow the real CLI's contract: `im +messages-mget` answers with
`data.messages[]` (the message by its id, `content` the rendered text), and
`im +messages-resources-download` writes the resource to `--output` and
answers with `data.saved_path` / `data.size_bytes`. What a message's
resources are comes from $LARK_MOCK_RESOURCES (a JSON object: message id ->
{"content": rendered text, "files": {file key: path}}); a key with no file
fails like a token that expired, and LARK_MOCK_DOWNLOAD_FAIL makes every
download fail that way. $LARK_MOCK_MGET_FAIL fails every lookup instead.
"""
import json
import os
import select
import sys
import time

args = sys.argv[1:]
profile = None
# Every local profile the mock knows: name -> App ID, bot, owner. The second
# one exists only when LARK_MOCK_SECOND_PROFILE is set, so older scenarios
# keep listing exactly one bot.
PROFILES = {"smoke-profile": ("cli_smoke", "ou_bot", "Mock Bot", "ou_owner", "Mock Owner")}
second = os.environ.get("LARK_MOCK_SECOND_PROFILE")
if second:
    PROFILES[second] = ("cli_second", "ou_bot2", "Second Bot", "ou_owner2", "Second Owner")
if args[:1] == ["--profile"]:
    profile = args[1]
    args = args[2:]
    if profile not in PROFILES:
        sys.exit(2)
name = profile or "smoke-profile"
app_id, bot_open_id, bot_name, owner, owner_name = PROFILES[name]

def emit(value):
    print(json.dumps(value), flush=True)

if args == ["profile", "list"]:
    emit([{"name": n, "appId": v[0], "user": v[4], "tokenStatus": "valid"} for n, v in PROFILES.items()])
    sys.exit(0)
if args == ["whoami", "--as", "bot"]:
    emit({"profile": name, "appId": app_id, "brand": "feishu", "identity": "bot", "available": True})
    sys.exit(0)
if profile and args == ["api", "GET", "/open-apis/bot/v3/info", "--as", "bot"]:
    emit({"ok": True, "identity": "bot", "data": {"app_name": bot_name, "open_id": bot_open_id}})
    sys.exit(0)
if profile and args == ["whoami", "--as", "user"]:
    emit({"profile": name, "appId": app_id, "brand": "feishu", "identity": "user",
          "available": True, "onBehalfOf": {"openId": owner, "userName": owner_name}})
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
            # This process IS the managed gateway child (the Host execs this
            # script as `lark-cli`), so report our own pid. Reporting the
            # parent would name the Host itself; the smoke must never target it.
            with open(stop + ".pid", "w") as pid_file:
                print(os.getpid(), file=pid_file)
        events = os.environ.get("LARK_MOCK_MANAGED_EVENTS")
        if events:
            with open(events) as source:
                for line in source:
                    if line.strip():
                        emit(json.loads(line))
        else:
            if name == "smoke-profile":
                rows = [
                    ("om_managed_stranger", "ou_stranger", "p2p", "user", "ignored"),
                    ("om_managed_group", owner, "group", "user", "ignored"),
                    ("om_managed_app", owner, "p2p", "app", "ignored"),
                    ("om_managed_owner", owner, "p2p", "user", "hello from managed feishu"),
                    ("om_managed_outputs", owner, "p2p", "user", "/outputs"),
                ]
            else:
                # The second bot's owner asks one question; its reply must come
                # back through this bot only.
                rows = [("om_second_owner", owner, "p2p", "user", "hello from second feishu")]
            for message_id, sender, chat, sender_type, content in rows:
                emit(dict(type="im.message.receive_v1", message_type="text", message_id=message_id,
                          sender_id=sender, chat_type=chat, chat_id="oc_managed" if name == "smoke-profile" else "oc_second", sender_type=sender_type, content=content))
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
if args[:2] == ["im", "+messages-mget"]:
    # Like the real CLI: `data.messages[]`, the message by its id, with the
    # rendered `content` (an image `![Image](img_...)`, a file
    # `<file key="file_..." name="..."/>`), and the thread's replies, if any,
    # under the host message — never in place of it.
    if os.environ.get("LARK_MOCK_MGET_FAIL"):
        sys.stderr.write("[mget] mock: message not found\n")
        sys.stderr.flush()
        print(json.dumps({"ok": False, "error": {"code": 234006, "msg": "message not found"}}))
        sys.exit(1)
    ids = args[args.index("--message-ids") + 1].split(",") if "--message-ids" in args else []
    table = json.load(open(os.environ["LARK_MOCK_RESOURCES"])) if os.environ.get("LARK_MOCK_RESOURCES") else {}
    messages = [{"message_id": (table.get(m) or {}).get("returned_id", m), "msg_type": "post", "content": (table.get(m) or {}).get("content", "")} for m in ids]
    print(json.dumps({"ok": True, "data": {"messages": messages, "total": len(messages)}}))
    sys.exit(0)
if args[:2] == ["im", "+messages-resources-download"]:
    # Like the real CLI: the resource is saved at --output and the reply names
    # it; a key the table does not hold, or any key under
    # LARK_MOCK_DOWNLOAD_FAIL, fails like a lost token (non-zero, no envelope).
    key = args[args.index("--file-key") + 1] if "--file-key" in args else ""
    out = args[args.index("--output") + 1] if "--output" in args else ""
    if os.environ.get("LARK_MOCK_DOWNLOAD_LOG"):
        with open(os.environ["LARK_MOCK_DOWNLOAD_LOG"], "a") as log:
            print(key, file=log)
    table = json.load(open(os.environ["LARK_MOCK_RESOURCES"])) if os.environ.get("LARK_MOCK_RESOURCES") else {}
    source = None
    for entry in table.values():
        source = (entry.get("files") or {}).get(key, source)
    if os.environ.get("LARK_MOCK_DOWNLOAD_FAIL") or source is None or not out:
        sys.stderr.write("[download] mock: token expired\n")
        sys.stderr.flush()
        sys.exit(1)
    import shutil
    shutil.copyfile(source, out)
    print(json.dumps({"ok": True, "data": {"saved_path": out, "size_bytes": os.path.getsize(out)}}))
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
    # The Host's own words go out as plain text under their own idempotency-key
    # suffix — every `feishu_link.rs` `send(.., false, ..)` kind: status,
    # outputs-disabled, busy, attachment notice, err — while model answers
    # (`reply(.., "seq<N>", .., true)`) go out as markdown. The mock pins that
    # contract by key suffix, the field the Host derives it from, never by
    # message id.
    key = args[args.index("--idempotency-key") + 1]
    suffix = key.rsplit(":", 1)[-1]
    flag = "--text" if suffix in {"status", "outputs-disabled", "busy", "attachment", "err"} else "--markdown"
    assert [a for a in args if a in ("--text", "--markdown")] == [flag], (message_id, key, args)
    assert args[args.index(flag) + 1] == "-"
    rec = {"message_id": message_id, "text": sys.stdin.read(), "key": key, "flag": flag}
    if profile:
        rec["profile"] = profile
    rec["in_thread"] = "--reply-in-thread" in args
    with open(os.environ["LARK_MOCK_REPLIES"], "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print(json.dumps({"ok": True, "data": {"message_id": "om_reply_" + rec["key"][-8:]}}))
    sys.exit(0)
print(json.dumps({"ok": True}))
