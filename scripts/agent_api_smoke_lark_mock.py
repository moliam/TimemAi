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
# Opt-in: more local bots from a JSON map {name: app_id} (re-read per call, so
# a test can add bots while the Host runs). Each gets its own bot/owner ids.
extra_file = os.environ.get("LARK_MOCK_EXTRA_PROFILES")
if extra_file and os.path.exists(extra_file):
    with open(extra_file) as f:
        for i, (extra_name, extra_app) in enumerate(json.load(f).items()):
            PROFILES[extra_name] = (extra_app, f"ou_bot_x{i}", f"Bot {extra_name}", f"ou_owner_x{i}", f"Owner {extra_name}")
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
    # Opt-in consumer ledger for the save-and-connect driver: one line per
    # consumer start ({profile, pid, fail}), so a test can prove "exactly one
    # consumer was started for this binding" / "an unchanged binding was not
    # restarted" from the CLI's own record, never from clocks. Unset = no file,
    # no behaviour change.
    consumer_log = os.environ.get("LARK_MOCK_CONSUMER_LOG")
    # Opt-in failure knob: the profile named in the file LARK_MOCK_CONSUMER_FAIL_FILE
    # (re-read per consumer start, so a test can flip it while the Host runs)
    # has its consumer exit BEFORE its ready marker — a CLI that dies at
    # startup — so the Host's start fails for a binding that stays SAVED.
    consumer_fail_file = os.environ.get("LARK_MOCK_CONSUMER_FAIL_FILE")
    fail = False
    if consumer_fail_file and os.path.exists(consumer_fail_file):
        with open(consumer_fail_file) as f:
            fail = f.read().strip() == name
    if consumer_log:
        with open(consumer_log, "a") as log:
            log.write(json.dumps({"profile": name, "pid": os.getpid(), "fail": fail}) + "\n")
    if fail:
        sys.exit(0)
    # Opt-in ready gate: while the gate file names THIS profile, the consumer
    # stays alive but prints no ready marker yet (bounded wait), so a test can
    # hold a connection's start in flight. Any other content / no file = no gate.
    gate_file = os.environ.get("LARK_MOCK_READY_GATE_FILE")
    if gate_file:
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline and os.path.exists(gate_file) and open(gate_file).read().strip() == name:
            time.sleep(0.02)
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
        live = os.environ.get("LARK_MOCK_MANAGED_EVENTS_LIVE")
        if live:
            # Group-scope driver mode: tail an NDJSON file the test appends to,
            # so events can be injected after the listener is already running.
            # Stream position is explicit and durable: `<live>.offset` holds the
            # byte position the consumer has EMITTED up to (persisted after
            # every emitted batch; a missing file means 0). A fresh consumer on
            # reconnect resumes from that position, so events consumed by an
            # earlier consumer are never replayed (no reliance on Host dedup),
            # while events appended between consumers are still delivered.
            # The readiness marker is written only after the offset is applied.
            # EOF is polled, not busy.
            offset_file = live + ".offset"
            offset = 0
            if os.path.exists(offset_file):
                with open(offset_file) as f:
                    offset = int((f.read().strip() or "0"))
            with open(os.environ["LARK_MOCK_REPLIES"] + ".listener", "w") as ready:
                ready.write("ready\n")
            pending = b""
            while True:
                if os.path.exists(live):
                    emitted_to = offset
                    with open(live, "rb") as source:
                        source.seek(offset)
                        chunk = source.read()
                    if chunk:
                        pending += chunk
                        *lines, pending = pending.split(b"\n")
                        for line in lines:
                            emitted_to += len(line) + 1
                            if line.strip():
                                emit(json.loads(line))
                        offset = emitted_to
                        with open(offset_file, "w") as f:
                            f.write(str(offset))
                if select.select([sys.stdin], [], [], 0.05)[0] and not os.read(sys.stdin.fileno(), 1):
                    break
                if stop and os.path.exists(stop):
                    break
            sys.exit(0)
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
groups_file = os.environ.get("LARK_MOCK_GROUP_LIST")
# The joined-group listing of the selected bot. The driver may flip the
# listing unavailable at any time by creating `<groups_file>.down` (read per
# call): `im +chat-list` then fails like the real CLI (non-zero, error body),
# while `chats get` / `is_in_chat` keep answering, so a Host that narrows
# without the listing can, and one that adds IDs cannot.
# Every group-related call is appended to `<replies>.groups-argv` as one JSON
# line `{args, down}` so the driver can prove the membership proof used the
# joined list with bounded pagination and never one probe per selected ID.
def _group_call(kind, extra=None):
    with open(os.environ["LARK_MOCK_REPLIES"] + ".groups-argv", "a") as log:
        print(json.dumps({"kind": kind, "args": args, **(extra or {})}), file=log)
def _groups_rows():
    return json.load(open(groups_file))
if groups_file and args[:2] == ["im", "+chat-list"]:
    # lark-cli v1.0.101: `im +chat-list --as bot --types group --page-size 20
    # --format json [--page-token=<t>]` -> data.chats[] + has_more/page_token.
    # Realistic joined pages: the list file is re-read on every call (the
    # bot's membership is live), tokens are offsets, 20 rows per page by
    # default, and only a `group` chat_mode is listed for `--types group`.
    down = os.path.exists(groups_file + ".down")
    _group_call("chat-list", {"down": down, "profile": name})
    if down:
        print(json.dumps({"ok": False, "error": {"code": 99991400, "msg": "list unavailable"}}))
        sys.exit(1)
    page_size = int(args[args.index("--page-size") + 1]) if "--page-size" in args else 20
    token = next((a.split("=", 1)[1] for a in args if a.startswith("--page-token=")), None)
    rows = [r for r in _groups_rows() if r.get("chat_mode", "group") in ("group", "topic")]
    start = int(token) if token and token.isdigit() else 0
    page = rows[start:start + page_size]
    nxt = start + page_size
    emit({"ok": True, "identity": "bot", "data": {"chats": [{"chat_id": r["chat_id"], "name": r["name"]} for r in page],
                                                   "has_more": nxt < len(rows), "page_token": str(nxt) if nxt < len(rows) else ""}})
    sys.exit(0)
if groups_file and len(args) >= 3 and args[0] == "api" and args[1] == "GET" and args[2].endswith("/members/is_in_chat"):
    _group_call("is_in_chat", {"profile": name})
    chat = args[2].split("/")[-3]
    known = {r["chat_id"] for r in _groups_rows()}
    emit({"ok": True, "identity": "bot", "data": {"is_in_chat": chat in known}})
    sys.exit(0)
if groups_file and args[:3] == ["im", "chats", "get"] and "--chat-id" in args:
    _group_call("chats-get", {"profile": name})
    chat = args[args.index("--chat-id") + 1]
    row = next((r for r in _groups_rows() if r["chat_id"] == chat), None)
    if row is None:
        print(json.dumps({"ok": False, "error": {"code": 230001, "msg": "chat not found"}})); sys.exit(1)
    emit({"ok": True, "identity": "bot", "data": {"name": row["name"], "chat_mode": row.get("chat_mode", "group")}})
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
    rec["argv_flags"] = [a for a in args if a.startswith("--")]
    with open(os.environ["LARK_MOCK_REPLIES"], "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print(json.dumps({"ok": True, "data": {"message_id": "om_reply_" + rec["key"][-8:]}}))
    sys.exit(0)
print(json.dumps({"ok": True}))
