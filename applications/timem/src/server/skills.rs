//! Authenticated request/reply adapter. Keep documents and question snippets off broadcasts.
use super::*;
use timem_session::skills::{execute, SkillTarget};

const PAGE_SIZE: usize = 50;

fn targets(
    state: &AppState,
    source: &str,
    offset: usize,
) -> Result<(Vec<SkillTarget>, usize), String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let mut candidates: Vec<_> = sessions
        .values()
        .filter(|s| s.session_id != source)
        .collect();
    candidates.sort_unstable_by_key(|s| {
        (
            std::cmp::Reverse(s.turns.last().map(|t| t.created_at_ms)),
            s.ordinal,
        )
    });
    let total = candidates.len();
    let page = candidates
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .map(|session| {
            // The hello budget can omit entire timelines on the client. Use the live Host
            // projection and ignore synthetic timer/mail/approval/resume entries.
            let question = session
                .turns
                .iter()
                .rev()
                .flat_map(|turn| turn.user_entries.iter().rev())
                .find(|entry| {
                    matches!(
                        entry.kind.as_str(),
                        "task" | "supplement" | "toolgen_instruction"
                    ) && !entry.text.is_empty()
                })
                .map(|entry| {
                    let mut chars = entry.text.chars();
                    let mut excerpt = chars.by_ref().take(120).collect::<String>();
                    if chars.next().is_some() {
                        excerpt.push('…');
                    }
                    excerpt.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .unwrap_or_default();
            SkillTarget {
                session_id: session.session_id.clone(),
                display_name: session.display_name.clone(),
                question,
            }
        })
        .collect();
    Ok((page, total))
}

pub(super) fn handle(
    state: &AppState,
    request_id: Option<&str>,
    session_id: String,
    action: SkillAction,
) -> Result<Option<WireEvent>, String> {
    let request_id = request_id.ok_or("skill_request_id_required")?.to_string();
    let result = execute(
        &current_session_store(state)?,
        work_instruction_home(),
        &session_id,
        action,
        |id| {
            state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?
                .get(id)
                .map(|s| PathBuf::from(&s.current_dir))
                .ok_or_else(|| "skill_target_invalid".into())
        },
        |offset| targets(state, &session_id, offset),
    )?;
    let changed = match &result {
        SkillResult::Changed => Some(&session_id),
        SkillResult::Shared {
            target_session_id, ..
        } => Some(target_session_id),
        _ => None,
    };
    if let Some(id) = changed {
        publish_semantic(
            state,
            WireEvent::SkillsChanged {
                session_id: id.clone(),
            },
        );
    }
    Ok(Some(WireEvent::SkillResult {
        session_id,
        request_id,
        result,
    }))
}
