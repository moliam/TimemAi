use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, ActionRuntime, AgentCore};
use serde_json::Value;

/// Default and maximum entry count surfaced by `list`/`search`.
const MAILBOX_LIST_DEFAULT_COUNT: u64 = 20;
const MAILBOX_LIST_MAX_COUNT: u64 = 100;
/// Body preview length (characters) for `list` entries.
const MAILBOX_PREVIEW_CHARS: usize = 160;
/// Words kept around the first match in `search` previews.
const MAILBOX_SEARCH_WINDOW_WORDS: usize = 128;

/// `action` selects the operation: `send` (default when omitted), `list`,
/// `search`, or `read`. The read-side actions inspect the session's
/// host-owned mailbox.json directly (the same data plane the Web Host
/// persists), mirroring how memmgr lets the agent read its memory domain.
pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    match action.input_lower("action").as_str() {
        "" | "send" | "send_team" | "send_multi" | "reply" => execute_send(
            core,
            action,
            runtime,
            &action.input_str("msg"),
            None,
            crate::host::MailSendSource::Mailbox,
        ),
        "list" => ActionExecution::Completed(execute_list(core, action)),
        "search" => ActionExecution::Completed(execute_search(core, action)),
        "read" => ActionExecution::Completed(execute_read(core, action)),
        other => failed(&format!("unknown_action:{other}")),
    }
}

pub(crate) fn output_body(core: &AgentCore, id: &str) -> Result<String, &'static str> {
    load_mail_rows(core, Some(id), Some(1))
        .into_iter()
        .next()
        .map(|m| m.msg)
        .filter(|s| !s.is_empty())
        .ok_or("mail body unavailable")
}

pub(crate) fn check_output_target(
    core: &AgentCore,
    args: &serde_json::Value,
) -> Result<(), &'static str> {
    let fields = args.as_object().ok_or("expected mailbox object")?;
    if fields.keys().any(|k| {
        !matches!(
            k.as_str(),
            "to" | "action" | "mail_id" | "wakeup" | "resp_timeout" | "queue_timeout" | "max_wait"
        )
    }) {
        return Err("unexpected mailbox field; omit msg");
    }
    core.capabilities
        .validate_action_input("mailbox", args)
        .map_err(|_| "invalid mailbox fields")?;
    if fields.iter().any(|(key, v)| match key.as_str() {
        "action" => !v.is_string(),
        "wakeup" => !matches!(v.as_str(), Some("all" | "mention")),
        "max_wait" | "resp_timeout" | "queue_timeout" => v.as_str().and_then(parse_secs).is_none(),
        _ => false,
    }) {
        return Err("invalid mailbox action, wakeup or timeout");
    }
    let valid = |v: &serde_json::Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    let addressed = match args
        .get("action")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("send")
    {
        // `send` addresses one id, an array of ids, or the whole team (`all`)
        // and is validated by the same strict classifier the execution path
        // uses. The legacy `send_multi` keeps its pre-existing contract
        // verbatim (a nonempty array of nonblank ids), as the frozen v7 did.
        "send" => {
            matches!(
                classify_send_to(args.get("to")),
                SendAddress::Ids(_) | SendAddress::Team
            ) && !fields.contains_key("mail_id")
        }
        "send_multi" => {
            args["to"]
                .as_array()
                .is_some_and(|v| !v.is_empty() && v.iter().all(valid))
                && !fields.contains_key("mail_id")
        }
        "send_team" => !fields.contains_key("to") && !fields.contains_key("mail_id"),
        "reply" => {
            !fields.contains_key("to")
                && valid(&args["mail_id"])
                && mail_participants(core, args["mail_id"].as_str().unwrap_or_default()).is_some()
        }
        _ => false,
    };
    if !addressed {
        return Err(
            "expected send + to (an id, ids, or all), send_multi + to array, send_team or reply + existing mail_id",
        );
    }
    Ok(())
}

pub(crate) fn execute_send(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
    msg: &str,
    confirmed: Option<&mut Vec<String>>,
    source: crate::host::MailSendSource,
) -> ActionExecution {
    let kind = action.input_lower("action");
    let kind = if kind.is_empty() {
        "send"
    } else {
        kind.as_str()
    };
    if msg.trim().is_empty() {
        return failed(
            "Cannot send mail: the `msg` body is required (detail: msg_required). Provide \
             the mail text and retry.",
        );
    }
    // `queue_timeout` supersedes the legacy `max_wait` name; both accept the
    // `300s` / `300` / `-1` syntax. `resp_timeout` is new. `queue_timeout` is
    // legacy: mail is always delivered immediately, the value is persisted
    // with the envelope but no longer gates delivery.
    let queue_raw = str_field(action, "queue_timeout");
    let legacy_raw = str_field(action, "max_wait");
    let queue_timeout = parse_secs(if queue_raw.is_empty() {
        &legacy_raw
    } else {
        &queue_raw
    })
    .unwrap_or(crate::host::MAILBOX_DEFAULT_QUEUE_TIMEOUT_SECS);
    let resp_timeout = parse_secs(&str_field(action, "resp_timeout"))
        .unwrap_or(crate::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS);
    // Addressing modes. `send` takes one mailbox id, an array of ids, or
    // `all` for the whole team; every mode resolves to a deduplicated
    // recipient list so the Host performs one delivery with one mail id
    // every participant shares. `send_team` and `send_multi` are the legacy
    // action names for the team and array shapes and stay accepted.
    // `all` is a team address only under the documented `send`. The legacy
    // `send_multi` keeps its v7 path verbatim — the lenient list parser with
    // its comma split, the `tos` alias — and simply never resolves to a team:
    // a stray `all` there is an ordinary address the Host refuses per recipient.
    let (recipients, audience) = match kind {
        "send" => match classify_send_to(action.raw_input.get("to")) {
            SendAddress::Missing => return failed(SEND_TO_REQUIRED),
            SendAddress::Invalid => return failed(SEND_TO_INVALID),
            SendAddress::Team => (Vec::new(), "team"),
            SendAddress::Ids(tos) => {
                let audience = if tos.len() > 1 { "multi" } else { "direct" };
                (tos, audience)
            }
        },
        // The Host owns team membership, so the recipient list is expanded
        // there from the sender's current team; the model never enumerates.
        "send_team" => (Vec::new(), "team"),
        "send_multi" => {
            let mut tos = action.input_list("to");
            tos.extend(action.input_list("tos"));
            let tos = dedupe_nonempty(tos);
            if tos.is_empty() {
                // v7 wording verbatim: the legacy name has no team form, so
                // the retry hint must not suggest `all`.
                return failed(
                    "Cannot send mail: `to` must list at least one mailbox id (detail: \
             to_required). Pass an array of ids, for example [\"id_1a2b3c4d\", \"id_9f8e7d6c\"].",
                );
            }
            (tos, "multi")
        }
        // Reply keeps a conversation among exactly the participants of the
        // mail being answered: sender plus every other recipient, minus self.
        "reply" => {
            let mail_id = str_field(action, "mail_id");
            if mail_id.is_empty() {
                return failed(
                    "Cannot reply: `mail_id` of the mail you answer is required (detail: \
             mail_id_required). Use the id from `list` or a prior send result.",
                );
            }
            let Some(participants) = mail_participants(core, &mail_id) else {
                return failed(&format!(
                    "Cannot reply: no mail with id {mail_id} in this mailbox (detail: \
             mail_not_found)."
                ));
            };
            let own = mailbox_own_name(core).unwrap_or_default();
            // Addresses may be written `id_x` (Host canonical) or bare `x`
            // (own mailbox file); compare without the prefix so a reply never
            // sends back to the sender.
            let tos = dedupe_nonempty(
                participants
                    .into_iter()
                    .filter(|peer| bare_mailbox_id(peer) != bare_mailbox_id(&own))
                    .collect(),
            );
            if tos.is_empty() {
                return failed(
                    "Cannot reply: that mail has no other participant to answer (detail: \
             no_recipients).",
                );
            }
            (tos, "reply")
        }
        _ => (Vec::new(), ""),
    };
    // Every recipient is woken on delivery, the same as a direct send; the
    // body decides nothing. `wakeup` is kept so older callers that still send
    // `mention`/`all` are not rejected, but it changes nothing on the Host.
    let wakeup = match str_field(action, "wakeup").to_ascii_lowercase().as_str() {
        "mention" => "mention",
        "all" => "all",
        _ => "all",
    };
    let session_id = core.current_session_id();
    // The runtime owns mail-id assignment: the Host persists the envelope and
    // answers with the id it assigned, so the action result and every later
    // receipt name the same id. The tool only correlates the request.
    let reply = match runtime.request_mail_send(&crate::host::mailbox_audience_send_topic_event(
        session_id,
        &recipients,
        audience,
        wakeup,
        msg,
        queue_timeout,
        resp_timeout,
        &mailbox_send_request_id(),
        source,
    )) {
        Some(reply) => reply,
        None => {
            return failed(
                "The Host did not confirm this send (detail: mailbox_runtime_unavailable). \
             Delivery is unknown; check your sent mail before retrying.",
            )
        }
    };
    let mail_id = reply.mail_id;
    // The Host refuses some sends before anything is addressed (no team, body
    // over capacity, id taken). The ledger entry is `failed` and a notice
    // follows; the result must say so instead of claiming a delivery.
    if let Some(error) = reply.error {
        return failed(&format!(
            "Mail not sent (mail id {mail_id}): {error}. Nothing was delivered; a [mailbox] failure notice will name this id."
        ));
    }
    // A partial or unconfirmed hand-off is never terminal for emit_content.
    if let Some(confirmed) = confirmed {
        let count_ok = match reply.accepted_count {
            Some(n) if audience == "team" => n > 0,
            Some(n) => n > 0 && n == recipients.len(),
            None => audience == "direct",
        };
        if !count_ok
            || mail_id.trim().is_empty()
            || !reply.failed_recipients.is_empty()
            || reply.unresolved_team_members > 0
        {
            return failed("Mail partially accepted or unconfirmed. Inspect sent mail; do not automatically resend.");
        }
        confirmed.clone_from(&recipients);
    }
    let target = match audience {
        "team" => "the team".to_string(),
        "multi" | "reply" => format!("{} recipients", recipients.len()),
        _ => format!(
            "mailbox {}",
            recipients.first().map(String::as_str).unwrap_or("")
        ),
    };
    // The Host waits briefly after sending; when the receiver consumed the
    // mail within that window the read receipt folds into this result and
    // no separate [mailbox] notice follows.
    // A direct send keeps its historical result text verbatim; only a group
    // audience adds the delivery-mode and reply guidance.
    let group = audience != "direct";
    let head = if group {
        format!("Mail sent to {target} (mail id {mail_id}, {audience})")
    } else {
        format!("Mail sent to {target} (mail id {mail_id})")
    };
    if group && (!reply.failed_recipients.is_empty() || reply.unresolved_team_members > 0) {
        return ActionExecution::Completed(ActionOutcome::completed(format!(
            "Mail partially sent (mail id {mail_id}): {} recipient(s) accepted for delivery; failed addresses: {}; team members whose mailbox could not be opened: {}. Do not resend to recipients already accepted.",
            reply.accepted_count.unwrap_or_default(),
            if reply.failed_recipients.is_empty() { "none".to_string() } else { reply.failed_recipients.join(", ") },
            reply.unresolved_team_members,
        )));
    }
    if group && reply.initially_read {
        return ActionExecution::Completed(ActionOutcome::completed(format!(
            "{head}: at least one recipient accepted the hand-off; this does not confirm delivery to every recipient. Reply with action `reply` and this mail id to answer the thread."
        )));
    }
    if reply.initially_read {
        return ActionExecution::Completed(ActionOutcome::completed(format!(
            "{head} and already consumed by receiver."
        )));
    }
    let resp_text = if resp_timeout < 0 {
        "no read-receipt deadline".to_string()
    } else {
        format!("you will be notified if it is not read within {resp_timeout}s")
    };
    let wake_note = if group {
        " Every recipient is woken on delivery; queued recipients may be reached later."
    } else {
        ""
    };
    let reply_note = if group {
        " Reply with action `reply` and this mail id to answer everyone."
    } else {
        ""
    };
    ActionExecution::Completed(ActionOutcome::completed(format!(
        "{head}: {resp_text}.{wake_note}{reply_note} A read receipt, timeout, or failure notice will arrive as a [mailbox] message naming this id."
    )))
}

const SEND_TO_REQUIRED: &str = "Cannot send mail: the recipient in `to` is required (detail: \
     to_required). Pass a mailbox id, an array of ids, or \"all\" for the whole team, and retry.";
const SEND_TO_INVALID: &str = "Cannot send mail: `to` mixes \"all\" with mailbox ids (detail: \
     to_invalid). Send \"all\" alone for the whole team, or list the ids without \"all\".";

/// The strict `send` classifier. Only the documented shapes are recognised:
/// a native array, a JSON-stringified array (models do stringify), or one
/// nonblank string. There is deliberately no comma fallback: `"id_a,id_b"` is
/// one (undeliverable) address, never a widened recipient list.
///
/// The team address is the **scalar** `"all"` and nothing else. An `all`
/// anywhere inside an array — native or stringified, alone or beside ids — is
/// ambiguous and refused, so the array form can never be upgraded to a blast
/// and deduplication can never turn `["all","id_all"]` into a team send.
#[derive(Debug, PartialEq)]
pub(crate) enum SendAddress {
    Missing,
    Invalid,
    Team,
    Ids(Vec<String>),
}

pub(crate) fn classify_send_to(value: Option<&Value>) -> SendAddress {
    let Some(value) = value else {
        return SendAddress::Missing;
    };
    match value {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                return SendAddress::Missing;
            }
            // A stringified array is handled by the array rules below; a bare
            // string is exactly one address.
            if let Ok(parsed) = serde_json::from_str::<Vec<String>>(text) {
                return classify_send_items(&parsed);
            }
            if text.eq_ignore_ascii_case("all") {
                return SendAddress::Team;
            }
            SendAddress::Ids(vec![text.to_string()])
        }
        Value::Array(items) => {
            let parsed: Vec<String> = items
                .iter()
                .map(|item| item.as_str().map(str::to_string).unwrap_or_default())
                .collect();
            classify_send_items(&parsed)
        }
        _ => SendAddress::Missing,
    }
}

fn classify_send_items(items: &[String]) -> SendAddress {
    // Judge `all` on the raw items before deduplication: `id_all` and `all`
    // share a bare key, so dedup first would silently drop the `all` and
    // turn the array into a direct send to `id_all`.
    let has_all = items.iter().any(|to| to.trim().eq_ignore_ascii_case("all"));
    let tos = dedupe_nonempty(items.to_vec());
    if tos.is_empty() {
        return SendAddress::Missing;
    }
    if has_all {
        return SendAddress::Invalid;
    }
    SendAddress::Ids(tos)
}

/// Non-empty, trimmed, order-preserving deduplication of mailbox ids; two
/// spellings of one address (`id_x` / `x`) collapse to the first one seen.
fn dedupe_nonempty(values: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && seen.insert(bare_mailbox_id(value)))
        .collect()
}

/// The address without its `id_` prefix; mirrors the Host's
/// `normalize_mailbox_id` so both sides recognise the same spelling.
fn bare_mailbox_id(value: &str) -> String {
    value
        .trim()
        .strip_prefix("id_")
        .unwrap_or(value.trim())
        .to_string()
}

/// Participants of one mail in this mailbox: `from` plus every `recipients`
/// entry recorded by the Host on the body, falling back to the peer when the
/// body predates group mail. `None` when no such mail is indexed.
fn mail_participants(core: &AgentCore, mail_id: &str) -> Option<Vec<String>> {
    let rows = load_mail_rows(core, Some(mail_id), Some(1));
    let row = rows.into_iter().next()?;
    let mut participants = if row.direction == "in" {
        vec![row.peer.clone()]
    } else {
        Vec::new()
    };
    let body = std::fs::read(
        core.memory_file()
            .parent()?
            .join("mail")
            .join(format!("mail_{mail_id}.json")),
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())?;
    participants.extend(
        body.get("recipients")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string),
    );
    if participants.is_empty() {
        participants.push(row.peer);
    }
    Some(dedupe_nonempty(participants))
}

/// Correlation id for one mailbox send round-trip. This is not a mail id: the
/// Host assigns that when it persists the envelope and answers this request.
fn mailbox_send_request_id() -> String {
    let mut random = [0u8; 8];
    if crate::os::fill_secure_random(&mut random).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or_default();
        random =
            (nanos ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).to_le_bytes();
    }
    format!("mailbox_send_{:016x}", u64::from_le_bytes(random))
}

/// The session's own address, read from the same host-owned file as the mail
/// index. `list` surfaces it on demand, so the prompt no longer has to carry
/// a mailbox note on every request.
fn mailbox_own_name(core: &AgentCore) -> Option<String> {
    let raw = std::fs::read_to_string(mailbox_json_path(core)?).ok()?;
    let state = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    let name = str_value(&state, "mailbox_name");
    (!name.is_empty()).then_some(name)
}

fn execute_list(core: &AgentCore, action: &ParsedAction) -> ActionOutcome {
    let count = list_count(action);
    let rows = load_mail_rows(core, None, Some(count));
    let own = mailbox_own_name(core)
        .map(|name| format!("Your mailbox: {name}\n"))
        .unwrap_or_default();
    if rows.is_empty() {
        return ActionOutcome::completed(format!(
            "Action result: mailbox\n{own}mailbox is empty: no mail yet"
        ));
    }
    let total = rows.len();
    let shown = total.min(count);
    let mut text = format!(
        "Action result: mailbox\n{own}Most recent {shown} of {total} mails (in + out), newest first:"
    );
    for row in rows.iter().take(shown) {
        text.push('\n');
        text.push_str(&format_mail_line(row));
        let preview = preview_chars(&row.msg, MAILBOX_PREVIEW_CHARS);
        if !preview.is_empty() {
            text.push_str("\n  ");
            text.push_str(&preview);
        }
    }
    ActionOutcome::completed(text)
}

fn execute_search(core: &AgentCore, action: &ParsedAction) -> ActionOutcome {
    let query = action.input_str("query");
    if query.is_empty() {
        return ActionOutcome::failed(
            "Action result: mailbox\nerror: Cannot search mail: `query` is required \
             (detail: query_required). Provide the text to search for, or use list to \
             show recent mail.",
        );
    }
    let rows = load_mail_rows(core, None, None);
    let query_lower = query.to_lowercase();
    let matches: Vec<&MailRow> = rows
        .iter()
        .filter(|row| row.msg.to_lowercase().contains(&query_lower))
        .collect();
    if matches.is_empty() {
        return ActionOutcome::completed(format!(
            "Action result: mailbox\nno mail matching \"{query}\""
        ));
    }
    let count = list_count(action);
    let shown = matches.len().min(count);
    let mut text = format!(
        "Action result: mailbox\nFound {} mails matching \"{query}\", showing {shown}:",
        matches.len()
    );
    for row in matches.into_iter().take(shown) {
        text.push('\n');
        text.push_str(&format_mail_line(row));
        let preview = preview_words(&row.msg, &query_lower, MAILBOX_SEARCH_WINDOW_WORDS);
        if !preview.is_empty() {
            text.push_str("\n  ");
            text.push_str(&preview);
        }
    }
    ActionOutcome::completed(text)
}

fn execute_read(core: &AgentCore, action: &ParsedAction) -> ActionOutcome {
    let mail_id = action.input_str("mail_id");
    if mail_id.is_empty() {
        return ActionOutcome::failed(
            "Action result: mailbox\nerror: Cannot read a mail: `mail_id` is required \
             (detail: mail_id_required). Use the exact mail id shown in the mailbox \
             list or a prior send result.",
        );
    }
    let rows = load_mail_rows(core, Some(&mail_id), Some(1));
    match rows.iter().find(|row| row.id == mail_id) {
        Some(row) => ActionOutcome::completed(format!(
            "Action result: mailbox\n{}\n{}",
            format_mail_line(row),
            row.msg
        )),
        None => {
            ActionOutcome::completed(format!("Action result: mailbox\nno mail with id {mail_id}"))
        }
    }
}

/// One merged mailbox entry: received ("in") or sent ("out") mail.
struct MailRow {
    id: String,
    direction: &'static str,
    peer: String,
    state: String,
    msg: String,
    created_at_ms: u128,
}

/// The session's host-owned mailbox.json lives beside the session metadata,
/// exactly where the Web Host persists mail state.
fn mailbox_json_path(core: &AgentCore) -> Option<std::path::PathBuf> {
    let memory_dir = core.memory_file().parent()?.to_path_buf();
    Some(
        memory_dir
            .join("sessions")
            .join(core.current_session_id())
            .join("mailbox.json"),
    )
}

/// Load the body-free session index and assemble bodies from the mem-wide
/// mail ledger, newest first. Missing/malformed files behave as an empty box.
fn load_mail_rows(
    core: &AgentCore,
    only_id: Option<&str>,
    body_limit: Option<usize>,
) -> Vec<MailRow> {
    let mut rows: Vec<MailRow> = Vec::new();
    let memory_file = core.memory_file();
    let Some(memory_dir) = memory_file.parent() else {
        return rows;
    };
    let Some(path) = mailbox_json_path(core) else {
        return rows;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return rows;
    };
    let Ok(state) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return rows;
    };
    for entry in state
        .get("entries")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = str_value(entry, "id");
        let direction = str_value(entry, "dir");
        if id.is_empty()
            || !matches!(direction.as_str(), "in" | "out")
            || only_id.is_some_and(|wanted| wanted != id)
        {
            continue;
        }
        let state = str_value(entry, "state");
        rows.push(MailRow {
            direction: if direction == "in" { "in" } else { "out" },
            peer: str_value(entry, "peer"),
            state: if direction == "in" && state == "queued" {
                "unread".to_string()
            } else {
                state
            },
            msg: String::new(),
            id,
            created_at_ms: u128_value(entry, "created_at_ms"),
        });
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.created_at_ms));
    let body_count = body_limit.unwrap_or(rows.len()).min(rows.len());
    for row in rows.iter_mut().take(body_count) {
        let body_path = memory_dir
            .join("mail")
            .join(format!("mail_{}.json", row.id));
        row.msg = std::fs::read(body_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .map(|mail| str_value(&mail, "msg"))
            .unwrap_or_default();
    }
    rows
}

fn format_mail_line(row: &MailRow) -> String {
    format!(
        "[{}] {} {} {} {}",
        row.id,
        row.direction,
        row.peer,
        format_ms(row.created_at_ms),
        row.state
    )
}

fn preview_chars(msg: &str, max_chars: usize) -> String {
    if msg.chars().count() <= max_chars {
        return msg.to_string();
    }
    format!("{}...", msg.chars().take(max_chars).collect::<String>())
}

/// One case-insensitive body match, previewed as up to `window` words before
/// and after the first matched word, with ellipses marking truncation.
fn preview_words(msg: &str, query_lower: &str, window: usize) -> String {
    let words = split_words(msg);
    if words.is_empty() {
        return String::new();
    }
    let lower = msg.to_lowercase();
    let Some(byte_pos) = lower.find(query_lower) else {
        return preview_chars(msg, MAILBOX_PREVIEW_CHARS);
    };
    let match_char = lower[..byte_pos].chars().count();
    let matched = words
        .partition_point(|(_, end, _)| *end <= match_char)
        .min(words.len() - 1);
    let from = matched.saturating_sub(window);
    let to = (matched + window + 1).min(words.len());
    let mut out = String::new();
    if from > 0 {
        out.push_str("... ");
    }
    for (index, (_, _, word)) in words[from..to].iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    if to < words.len() {
        out.push_str(" ...");
    }
    out
}

/// Whitespace-delimited words as `(char_start, char_end, text)` triples.
fn split_words(msg: &str) -> Vec<(usize, usize, &str)> {
    let mut words: Vec<(usize, usize, &str)> = Vec::new();
    let mut word_start: Option<(usize, usize)> = None; // (char index, byte index)
    let mut char_count = 0;
    for (byte_idx, ch) in msg.char_indices() {
        if ch.is_whitespace() {
            if let Some((start_char, start_byte)) = word_start.take() {
                words.push((start_char, char_count, &msg[start_byte..byte_idx]));
            }
        } else if word_start.is_none() {
            word_start = Some((char_count, byte_idx));
        }
        char_count += 1;
    }
    if let Some((start_char, start_byte)) = word_start {
        words.push((start_char, char_count, &msg[start_byte..]));
    }
    words
}

/// UTC timestamp as `YYYY-MM-DD HH:MM:SS`, via Hinnant's civil-from-days.
fn format_ms(ms: u128) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn list_count(action: &ParsedAction) -> usize {
    action
        .input_u64("count")
        .unwrap_or(MAILBOX_LIST_DEFAULT_COUNT)
        .clamp(1, MAILBOX_LIST_MAX_COUNT) as usize
}

fn str_value(mail: &serde_json::Value, key: &str) -> String {
    mail.get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn u128_value(mail: &serde_json::Value, key: &str) -> u128 {
    mail.get(key)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u128
}

fn parse_secs(raw: &str) -> Option<i64> {
    raw.trim().trim_end_matches('s').trim().parse::<i64>().ok()
}

fn str_field(action: &ParsedAction, key: &str) -> String {
    action.input_str(key)
}

fn failed(error: &str) -> ActionExecution {
    ActionExecution::Completed(ActionOutcome::failed(format!(
        "Action result: mailbox\nerror: {error}"
    )))
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_mailbox_tests.rs"]
mod tests;
