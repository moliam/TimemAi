//! Authenticated request/reply adapter. Keep documents and question snippets off broadcasts.
use super::*;
pub(super) use timem_session::skills::execute;
use timem_session::skills::{execute_defaults, SkillTarget};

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

/// Other Sessions that share the source Session's group. An ungrouped Session has
/// none: "same group" never widens to unrelated Sessions of this memory space.
/// The other members a group skill share writes into: only members that
/// pass team admission. An archived member (history read-only, all work
/// stopped) and a member of a team that has not confirmed its roles yet are
/// left out, so their saved skill selection is never written by a share.
/// Admission takes the session and MEM locks, so it runs after the session
/// snapshot is released.
pub(super) fn group_sessions(state: &AppState, source: &str) -> Result<Vec<String>, String> {
    let mut members: Vec<_> = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let source = sessions
            .get(source)
            .ok_or_else(|| "session_not_found".to_string())?;
        let Some(group_id) = source.group_id.as_deref() else {
            return Ok(Vec::new());
        };
        sessions
            .values()
            .filter(|session| {
                session.session_id != source.session_id
                    && session.group_id.as_deref() == Some(group_id)
            })
            .map(|session| (session.ordinal, session.session_id.clone()))
            .collect()
    };
    members.sort_unstable();
    members.retain(|(_, id)| super::teams::admission(state, id).is_ok());
    Ok(members.into_iter().map(|(_, id)| id).collect())
}

pub(super) fn handle_defaults(
    state: &AppState,
    request_id: Option<&str>,
    action: DefaultSkillAction,
) -> Result<Option<WireEvent>, String> {
    let request_id = request_id.ok_or("skill_request_id_required")?.to_string();
    // Restore publishes progressively and freezes legacy selections as it goes.
    // Do not change the template or target a partial set until that finishes.
    if !matches!(
        action,
        DefaultSkillAction::Scan | DefaultSkillAction::Content { .. }
    ) && state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err("skill_sessions_restoring".into());
    }
    let (result, builtins_changed) = execute_defaults(
        &current_session_store(state)?,
        SkillLocations::from_env(),
        action,
        || {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?;
            // Bound the target snapshot. Never silently truncate to the visible page.
            const MAX_APPLY_TARGETS: usize = 4096;
            if sessions.len() > MAX_APPLY_TARGETS {
                return Err("skill_target_limit".into());
            }
            Ok(sessions
                .values()
                .map(|s| (s.session_id.clone(), PathBuf::from(&s.current_dir)))
                .collect())
        },
    )?;
    let sessions_changed = builtins_changed
        || matches!(&result, SkillResult::AppliedAll { report } if report.updated > 0);
    let template_changed = matches!(result, SkillResult::Changed);
    if template_changed || sessions_changed {
        publish_semantic(
            state,
            WireEvent::DefaultSkillsChanged {
                sessions_changed,
                template_changed,
            },
        );
    }
    Ok(Some(WireEvent::DefaultSkillResult { request_id, result }))
}

pub(super) fn handle(
    state: &AppState,
    request_id: Option<&str>,
    session_id: String,
    action: SkillAction,
) -> Result<Option<WireEvent>, String> {
    let request_id = request_id.ok_or("skill_request_id_required")?.to_string();
    // A share writes another Session's saved selection through this lookup.
    // The sender passed the frozen-member gate; each share target is held to
    // the same admission the group share applies, so an archived member, a
    // team awaiting its mapping or an unsupported team never has its
    // selection written by a share (legacy target-wins and the explicit
    // repair alike). Reads and an Agent's own changes keep the plain cwd.
    let admits_share_targets = matches!(
        action,
        SkillAction::Share { .. } | SkillAction::ShareGroup { .. }
    );
    let result = execute(
        &current_session_store(state)?,
        SkillLocations::from_env(),
        &session_id,
        action,
        |id| {
            let cwd = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                sessions
                    .get(id)
                    .map(|s| PathBuf::from(&s.current_dir))
                    .ok_or_else(|| "skill_target_invalid".to_string())?
            };
            // Admission takes locks, so the session snapshot is released first.
            if admits_share_targets && id != session_id {
                super::teams::admission(state, id)?;
            }
            Ok(cwd)
        },
        |offset| targets(state, &session_id, offset),
        || group_sessions(state, &session_id),
    )?;
    // Tell every client whose saved selection may have changed to re-query it. The
    // requester additionally gets the private merge report below.
    match &result {
        SkillResult::Changed => vec![session_id.clone()],
        // Only a refresh that actually recovered something wrote the file;
        // an empty `recovered` changed nothing and invalidates nobody.
        SkillResult::Refreshed { recovered, .. } if !recovered.is_empty() => {
            vec![session_id.clone()]
        }
        SkillResult::Shared {
            target_session_id, ..
        } => vec![target_session_id.clone()],
        SkillResult::SharedGroup { .. } => group_sessions(state, &session_id)?,
        _ => Vec::new(),
    }
    .into_iter()
    .for_each(|id| {
        publish_semantic(state, WireEvent::SkillsChanged { session_id: id });
    });
    Ok(Some(WireEvent::SkillResult {
        session_id,
        request_id,
        result,
    }))
}
