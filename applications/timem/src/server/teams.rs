//! Team administration: creation, the one-time role mapping of a team from
//! before roles, member add/archive, and the gates that keep a pending or
//! archived member from working. The manifest (`session_groups.json`) is the
//! authority for who is in a team, with which role and index and under which
//! name; every Session-side fact (name, blocked input) is projected from it.
//!
//! Rules, all fail closed:
//! - A member is never renamed, re-roled or moved by a command; only the
//!   one-time mapping names it, and only an add creates members.
//! - Nothing works for a team awaiting its mapping and nothing is rewritten
//!   on disk for it before the user confirms the whole mapping.
//! - Archiving closes admission first, then stops the work.
//! - The admin is told about a successful roster edit after the new roster
//!   is on disk and projected, never before.
use super::*;

/// Entry kind of a Host-originated team notice (never a user message).
pub(super) const TEAM_NOTICE_KIND: &str = "team_notice";

/// What restore learned about one Session from the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TeamGate {
    /// The member's role key: a built-in role's wire name or `custom:<id>`.
    pub role: Option<TeamRoleKey>,
    pub index: Option<u32>,
    pub archived: bool,
    pub pending: bool,
    pub blocked_reason: Option<&'static str>,
    /// Restore removed this Agent's file: it was created for a team edit
    /// that never reached the manifest (an interrupted create or add). It is
    /// neither projected nor given a worker.
    pub discarded: bool,
}

impl TeamGate {
    pub fn independent() -> Self {
        Self {
            role: None,
            index: None,
            archived: false,
            pending: false,
            blocked_reason: None,
            discarded: false,
        }
    }

    fn discarded() -> Self {
        Self {
            discarded: true,
            ..Self::independent()
        }
    }

    /// A worker (and with it timers, external input and mail) exists only
    /// for a member that may work.
    pub fn worker_allowed(&self) -> bool {
        self.blocked_reason.is_none()
    }
}

/// The manifest facts of `session_id`, or `None` for an independent Agent.
pub(super) fn membership(
    state: &AppState,
    session_id: &str,
) -> Result<Option<(SessionGroup, TeamMember)>, String> {
    let group_id = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .get(session_id)
            .ok_or("session_not_found")?
            .group_id
            .clone()
    };
    let Some(group_id) = group_id else {
        return Ok(None);
    };
    let mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let Some(group) = mem.session_groups.iter().find(|group| group.id == group_id) else {
        // A `group_id` that names no team (a draft not yet saved, a torn
        // store): the Session is not trusted as independent.
        return Err("session_team_migration_required".into());
    };
    let Some(member) = group.member(session_id) else {
        // In the team but not in its manifest: fail closed like restore.
        return Err("session_team_migration_required".into());
    };
    Ok(Some((group.clone(), member.clone())))
}

/// Admission for anything that would make a Session work: a submitted turn,
/// a supplement, an external request, mail delivery, a timer. Rendered by
/// the client as `input_blocked_reason`; the Host is the only judge.
pub(super) fn admission(state: &AppState, session_id: &str) -> Result<(), String> {
    let Some((group, member)) = membership(state, session_id)? else {
        return Ok(());
    };
    // Decided at the last roster sync, not by reading the disk here.
    let roster_unavailable = state.sessions.lock().ok().and_then(|sessions| {
        sessions
            .get(session_id)
            .and_then(|session| session.roster_unavailable.clone())
    });
    if let Some(reason) = roster_unavailable {
        return Err(reason);
    }
    if member.archived {
        return Err("session_archived".into());
    }
    if group.unsupported_version.is_some() {
        return Err("session_group_version_unsupported".into());
    }
    if group.migration_required() {
        return Err("session_team_migration_required".into());
    }
    Ok(())
}

/// Closed rule for every command that would let a member leave its team's
/// authority: rename, delete, move, reorder. Any Agent with a team (a
/// mapped member, a frozen member of a team awaiting its mapping, an
/// archived member, an unsupported team's member, a member still being
/// created) is refused: its name, role, history and existence belong to
/// the team. A team is left by archiving only.
pub(super) fn ensure_independent(state: &AppState, session_id: &str) -> Result<(), String> {
    let in_team = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or("session_not_found")?
        .group_id
        .is_some();
    if in_team {
        return Err("session_is_team_member".into());
    }
    Ok(())
}

/// Restore hook: heals a member's name from the manifest (an interrupted
/// mapping wrote the manifest first and may not have reached this file),
/// and decides whether the restored Session gets a worker.
pub(super) fn restore_gate(state: &AppState, stored: &mut StoredSession) -> TeamGate {
    let Some(group_id) = stored.group_id.clone() else {
        if stored.team_pending.is_some() {
            // A marker without a team is nonsense; the row is independent.
            stored.team_pending = None;
        }
        return TeamGate::independent();
    };
    if let Some(pending_group) = stored.team_pending.clone() {
        // The row says it was being created for a team the manifest did not
        // yet name. Only the manifest decides what it is now, and only a
        // mapped (version 2) team may decide either way: a team awaiting its
        // mapping or of an unsupported version is never touched, so the row
        // stays frozen rather than being discarded on a guess.
        enum Verdict {
            Listed,
            NeverMember,
            Keep,
        }
        let verdict = match state.mem.lock() {
            Err(_) => Verdict::Keep,
            Ok(_) if pending_group != group_id => Verdict::Keep,
            Ok(mem) => match mem.session_groups.iter().find(|group| group.id == group_id) {
                // No such team in the manifest (the draft was never saved):
                // a version 2 edit always registers its draft before creating
                // a member, so a missing team means the edit was rolled back
                // or never committed. Discard.
                None => Verdict::NeverMember,
                Some(group)
                    if group.migration_required() || group.unsupported_version.is_some() =>
                {
                    Verdict::Keep
                }
                Some(group) if group.version.is_some() => match group.member(&stored.session_id) {
                    Some(_) => Verdict::Listed,
                    None => Verdict::NeverMember,
                },
                Some(_) => Verdict::Keep,
            },
        };
        match verdict {
            Verdict::Keep => {
                eprintln!(
                    "[timem_web_warning] session_team_pending_kept session_id={:?} group_id={:?}",
                    stored.session_id, group_id
                );
                return TeamGate {
                    role: None,
                    index: None,
                    archived: false,
                    pending: true,
                    blocked_reason: Some("team_migration_required"),
                    discarded: false,
                };
            }
            Verdict::Listed => {
                // The manifest names it (the write landed, the clearing
                // rewrite did not): it is a member; the marker goes with
                // the name rewrite below.
                stored.team_pending = None;
            }
            Verdict::NeverMember => {
                // Never a member: removed by identity (the marker), never by
                // name. Its file goes before any row exists; history, context
                // and mailbox of a never-admitted Agent are nothing to keep.
                match current_session_store(state)
                    .and_then(|store| store.delete_session(&stored.session_id))
                {
                    Ok(()) => {}
                    Err(error) => {
                        eprintln!(
                            "[timem_web_warning] session_team_pending_discard_failed session_id={:?} reason={error}",
                            stored.session_id
                        );
                        return TeamGate::discarded();
                    }
                }
                state.runtime_log.record(
                    "session_team_pending_discarded",
                    json!({ "session_id": stored.session_id, "group_id": group_id }),
                );
                return TeamGate::discarded();
            }
        }
    }
    // Everything that needs the manifest is read under one lock and copied
    // out; nothing below re-enters `mem` while it is held.
    enum Decision {
        Dangling,
        Unsupported,
        /// A mapped team that does not list this Session: an Agent whose
        /// creation was interrupted before the manifest named it (a
        /// crash between the Session file and the manifest write). It
        /// never was a member, so it is healed into an independent Agent.
        Orphan,
        Pending,
        Member {
            name: Option<String>,
            role: Option<TeamRoleKey>,
            index: Option<u32>,
            archived: bool,
        },
        Poisoned,
    }
    let decision = match state.mem.lock() {
        Err(_) => Decision::Poisoned,
        Ok(mem) => match mem.session_groups.iter().find(|group| group.id == group_id) {
            None => Decision::Dangling,
            Some(group) if group.unsupported_version.is_some() => Decision::Unsupported,
            Some(group) if group.migration_required() => Decision::Pending,
            Some(group) => match group.member(&stored.session_id) {
                None => Decision::Orphan,
                Some(member) => Decision::Member {
                    name: member.display_name.clone(),
                    role: member.role.clone(),
                    index: member.index,
                    archived: member.archived,
                },
            },
        },
    };
    let pending_gate = |reason: &'static str| TeamGate {
        role: None,
        index: None,
        archived: false,
        pending: true,
        blocked_reason: Some(reason),
        discarded: false,
    };
    match decision {
        Decision::Poisoned => pending_gate("team_migration_required"),
        Decision::Dangling | Decision::Orphan => {
            // A `group_id` that names no team, or a mapped team that does not
            // list this Session: the Session becomes an independent Agent
            // rather than being trusted with a team it is not in.
            state.runtime_log.record(
                "session_team_orphan_healed",
                json!({ "session_id": stored.session_id, "group_id": group_id }),
            );
            stored.group_id = None;
            TeamGate::independent()
        }
        Decision::Unsupported => pending_gate("team_migration_required"),
        Decision::Pending => pending_gate("team_migration_required"),
        Decision::Member { name: None, .. } => pending_gate("team_migration_required"),
        Decision::Member {
            name: Some(name),
            role,
            index,
            archived,
        } => {
            if stored.display_name != name {
                state.runtime_log.record(
                    "session_team_name_reconciled",
                    json!({ "session_id": stored.session_id, "from": stored.display_name, "to": name }),
                );
                stored.display_name = name;
                stored.team_pending = None;
                // Outside the manifest lock: the store takes `mem` itself.
                if let Ok(store) = current_session_store(state) {
                    if let Err(error) = store.upsert_session(stored) {
                        eprintln!(
                            "[timem_web_warning] session_team_name_reconcile_write_failed session_id={:?} reason={error}",
                            stored.session_id
                        );
                    }
                }
            }
            TeamGate {
                role,
                index,
                archived,
                pending: false,
                blocked_reason: archived.then_some("archived"),
                discarded: false,
            }
        }
    }
}

/// Projects the gate onto the restored row. Called after the row exists.
pub(super) fn apply_gate(state: &AppState, session_id: &str, gate: &TeamGate) {
    let Ok(mut sessions) = state.sessions.lock() else {
        return;
    };
    let Some(session) = sessions.get_mut(session_id) else {
        return;
    };
    session.team_role = gate.role.clone();
    session.team_index = gate.index;
    session.archived = gate.archived;
    session.input_blocked_reason = gate.blocked_reason;
    // The row is shown as a whole by the Hello that follows: a frozen
    // member (archived, or a team awaiting confirmation) carries no open
    // channel in it, whatever it saved.
    close_frozen_channels(session);
}

/// Mints the mailbox address of every active member now, so the roster a
/// member sees on its first request carries real addresses instead of the
/// placeholder the background tick would otherwise replace later. Each
/// member's own worker is told its address too.
pub(super) fn ensure_mailboxes(state: &AppState, group_id: &str) {
    for session_id in group_members(state, group_id) {
        let archived = state
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&session_id).map(|session| session.archived))
            .unwrap_or(false);
        if archived {
            continue;
        }
        if let Err(error) = load_mailbox_state(state, &session_id) {
            eprintln!(
                "[timem_web_warning] session_group_mailbox_mint_failed session_id={session_id:?} reason={error}"
            );
            continue;
        }
        if let Ok(worker) = primary_worker_handle(state, &session_id) {
            if let Err(error) = sync_worker_mailbox_name(state, &session_id, &worker) {
                eprintln!(
                    "[timem_web_warning] session_group_mailbox_sync_failed session_id={session_id:?} reason={error}"
                );
            }
        }
    }
}

/// Whether the on-disk prompt-context snapshot of `session_id` must
/// survive shutdown untouched: true for a member whose team awaits its
/// mapping, is of an unsupported version, or that is archived. Such a
/// member is restored without a worker until it is confirmed or read-only
/// forever, and the snapshot is the context its first request needs.
pub(super) fn snapshot_must_be_kept(state: &AppState, session_id: &str) -> bool {
    let membership = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(session_id).and_then(|s| s.group_id.clone()));
    let Some(group_id) = membership else {
        return false;
    };
    state
        .mem
        .lock()
        .ok()
        .and_then(|mem| {
            mem.session_groups
                .iter()
                .find(|group| group.id == group_id)
                .map(|group| {
                    group.migration_required()
                        || group.unsupported_version.is_some()
                        || group
                            .member(session_id)
                            .is_none_or(|member| member.archived)
                })
        })
        .unwrap_or(true)
}

/// Re-projects the team facts of every member of `group_id` onto its row.
/// Called after any manifest change so the client renders the Host's truth.
/// Projects one team's manifest facts onto its members' rows: name, role,
/// index, archived, why input is blocked. Pure (no IO, no second lock), so
/// the commit path can run it under the same locks a reader takes.
/// Closes the channel mirror of a frozen row on a copy a client is shown
/// as a whole (a snapshot, or a row at cold restore before its Hello): no
/// channel is open for it whatever it saved, the saved count stays. Pure;
/// the command path refuses the row anyway. Never applied to the live rows
/// of an edit: those keep their last published mirror so the edit still
/// sees a difference and publishes `SessionExternalInputChanged` to every
/// client already connected (`close_and_project`).
fn close_frozen_channels(session: &mut WebSession) {
    if session.input_blocked_reason.is_some() {
        session.external_input.general_api = false;
        session.external_input.feishu.listening = 0;
        session.accepts_external_input = false;
    }
}

fn project_rows<'a>(group: &SessionGroup, sessions: impl IntoIterator<Item = &'a mut WebSession>) {
    let unsupported = group.unsupported_version.is_some();
    let pending = unsupported || group.migration_required();
    for session in sessions {
        if session.group_id.as_deref() != Some(group.id.as_str()) {
            continue;
        }
        let Some(member) = group
            .members
            .iter()
            .find(|member| member.session_id == session.session_id)
        else {
            session.team_role = None;
            session.team_index = None;
            session.input_blocked_reason = Some("team_migration_required");
            continue;
        };
        if unsupported {
            session.team_role = None;
            session.team_index = None;
            session.input_blocked_reason = Some("team_migration_required");
            continue;
        }
        // Only a member the manifest now names loses its "not yet in the
        // manifest" marker; a row the manifest does not name keeps it, so
        // the next start discards it by identity instead of adopting it as
        // an independent Agent.
        if !pending && session.team_pending.as_deref() == Some(group.id.as_str()) {
            session.team_pending = None;
        }
        session.team_role = if pending { None } else { member.role.clone() };
        session.team_index = if pending { None } else { member.index };
        session.archived = member.archived;
        if let Some(name) = member.display_name.as_deref() {
            session.display_name = name.to_string();
        }
        session.input_blocked_reason = if member.archived {
            Some("archived")
        } else if pending {
            Some("team_migration_required")
        } else {
            None
        };
    }
}

/// Commits a team edit in two phases, never holding two locks together
/// (the Session write path takes Sessions → MEM, so MEM → Sessions here
/// would close a cycle): the manifest is written and swapped under the
/// `mem` lock, then the members' rows are projected (markers cleared,
/// roles, names, archive) under the `sessions` lock. Readers do not depend
/// on the second phase: a snapshot re-projects its own copy of the rows
/// from the manifest it read. The per-file rewrites happen outside both;
/// an interrupted one is healed by the next start from the manifest.
fn save_manifest_and_project(
    state: &AppState,
    groups: Vec<SessionGroup>,
    group_ids: &[&str],
) -> Result<(), String> {
    // Phase 1 (MEM lock only): the manifest is written and swapped. From
    // here the manifest is the authority every reader projects from.
    let committed: Vec<SessionGroup> = {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        save_session_groups(&mem.layout.memory_dir(), &groups)?;
        mem.session_groups = groups;
        group_ids
            .iter()
            .filter_map(|id| {
                mem.session_groups
                    .iter()
                    .find(|group| group.id == *id)
                    .cloned()
            })
            .collect()
    };
    // Phase 2 (Sessions lock only): the in-memory rows catch up with the
    // manifest, for the admission checks that read them. Readers never
    // depend on this phase: a snapshot re-projects its own copy of the rows
    // from the manifest it read (`project_snapshot_rows`), so a row still
    // showing the previous state here is corrected in the snapshot. The
    // two locks are never held together (the Session lock order with the
    // MEM lock is the other way round elsewhere).
    let mut rewrite: Vec<String> = Vec::new();
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        for group in &committed {
            let before: Vec<Option<String>> = sessions
                .values()
                .filter(|session| session.group_id.as_deref() == Some(group.id.as_str()))
                .map(|session| session.team_pending.clone())
                .collect();
            project_rows(group, sessions.values_mut());
            rewrite.extend(
                sessions
                    .values()
                    .filter(|session| session.group_id.as_deref() == Some(group.id.as_str()))
                    .zip(before)
                    .filter(|(session, was)| was.is_some() && session.team_pending.is_none())
                    .map(|(session, _)| session.session_id.clone()),
            );
        }
    }
    for session_id in rewrite {
        if let Err(error) = persist_web_session(state, &session_id) {
            eprintln!(
                "[timem_web_warning] session_team_pending_clear_failed session_id={session_id:?} reason={error}"
            );
        }
    }
    Ok(())
}

/// Re-projects, on the reader's own copy, every team member's row from the
/// team list it was read with: name, role, index, archive, blocked input
/// and the "not yet in the manifest" marker. A snapshot therefore shows
/// the manifest's truth for the rows as of that manifest, whatever phase
/// the in-memory rows are in. A row whose team the list does not know, or
/// does not name as a member, is dropped from the snapshot: it is a member
/// an edit is still creating (its marker may already be cleared in
/// memory while this list predates the commit), and the snapshot shows
/// the state before that edit. A pre-roles team is the exception: its
/// members are not in the list yet by design and are shown, frozen.
pub(super) fn project_snapshot_rows(groups: &[SessionGroup], sessions: &mut Vec<WebSession>) {
    sessions.retain(|session| {
        let Some(group_id) = session.group_id.as_deref() else {
            return true;
        };
        match groups.iter().find(|group| group.id == group_id) {
            // Unknown team or a draft: the edit has not committed for this
            // list; the row does not exist yet.
            None => false,
            Some(group) if group.draft => false,
            // A pre-roles team's members are listed by design and shown
            // frozen — unless the row is still being created for it (an
            // admin the confirm has not committed yet), which is not shown.
            Some(group) if group.migration_required() || group.unsupported_version.is_some() => {
                session.team_pending.is_none()
            }
            Some(group) => group.member(&session.session_id).is_some(),
        }
    });
    for session in sessions.iter_mut() {
        let Some(group_id) = session.group_id.as_deref() else {
            continue;
        };
        let Some(group) = groups.iter().find(|group| group.id == group_id) else {
            continue;
        };
        if group.draft {
            continue;
        }
        project_rows(group, std::slice::from_mut(session));
        close_frozen_channels(session);
    }
}

/// The groups as the client lists them, with every member's current
/// display name filled from the Session table for an unmapped team.
pub(super) fn summaries(state: &AppState) -> Result<Vec<SessionGroupSummary>, String> {
    let groups = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .session_groups
        .clone();
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    Ok(summaries_from(&groups, Some(&sessions)))
}

/// The projection of a team list already read. Drafts (a team edit in
/// flight) are invisible until they commit.
pub(super) fn summaries_from(
    groups: &[SessionGroup],
    sessions: Option<&BTreeMap<String, WebSession>>,
) -> Vec<SessionGroupSummary> {
    let groups = groups
        .iter()
        .filter(|group| !group.draft)
        .cloned()
        .collect::<Vec<_>>();
    let mut out = Vec::with_capacity(groups.len());
    for group in &groups {
        let mut summary = SessionGroupSummary::from(group);
        for member in &mut summary.members {
            if group.migration_required() || group.unsupported_version.is_some() {
                // The current name comes from the Session row; without a
                // row table the manifest's own copy (filled at load) stays.
                if let Some(name) = sessions
                    .and_then(|sessions| sessions.get(&member.session_id))
                    .map(|session| session.display_name.clone())
                {
                    member.display_name = name;
                }
            }
        }
        out.push(summary);
    }
    out
}

fn publish_groups(state: &AppState) {
    match summaries(state) {
        Ok(groups) => {
            publish_semantic(state, WireEvent::SessionGroupsUpdated { groups });
        }
        Err(error) => eprintln!("[timem_web_warning] session_groups_publish_failed: {error}"),
    }
}

/// Creates one member Agent (row, worker, name `<role label>-<index>`) without
/// touching the manifest. The caller adds the returned member to its
/// draft and persists the draft once; on failure the caller discards every
/// Agent it created so a failed edit leaves nothing behind. The role is the
/// member's role key (a built-in one or a role the team defines), and the
/// label is what its name is built from: the built-in role's display name or
/// the team-defined role's name.
fn create_member_agent(
    state: &AppState,
    group_id: &str,
    role: &TeamRoleKey,
    role_label: &str,
    index: u32,
    initial_prompts: SessionInitialPrompts,
    workspace_dir: Option<String>,
) -> Result<TeamMember, String> {
    let name = member_name(role_label, index);
    {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        ensure_agent_name_available_in(&sessions, &name, None, Some(group_id))?;
    }
    let session_id =
        create_session_for_team_member(state, group_id, &name, initial_prompts, workspace_dir)?;
    Ok(TeamMember {
        session_id,
        display_name: Some(name),
        role: Some(role.clone()),
        index: Some(index),
        role_name: Some(role_label.to_string()),
        archived: false,
    })
}

/// Removes Agents created for an edit that then failed before anything was
/// published: worker, rows, name. The manifest never named them.
fn discard_created_members(state: &AppState, created: &[TeamMember]) {
    for member in created.iter().rev() {
        if let Err(error) = discard_persisted_session(state, &member.session_id) {
            // The file stays marked `team_pending`: the next start discards
            // it by identity (never as a member, never by name).
            eprintln!(
                "[timem_web_warning] session_team_member_discard_failed session_id={:?} reason={error}",
                member.session_id
            );
        }
    }
}

/// Side effects of an archived member, after the manifest is saved: stop
/// its work. Admission was closed first (`close_admission`).
fn stop_work(state: &AppState, session_id: &str) -> Result<(), String> {
    for worker_id in session_worker_ids(state, session_id)? {
        state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?
            .shutdown_worker(&worker_id)?;
    }
    agent_api::close_turn(state, session_id, None);
    Ok(())
}

/// Settles the row of an archived member after its workers are gone, so
/// a reconnecting client sees the Host's truth and not the "working" the
/// stopped worker never got to retract: the live turn is interrupted in
/// history (it did not finish), the row has no active/pending turn, the
/// queue cannot continue, and the whole row is republished.
fn settle_archived_member(state: &AppState, session_id: &str) {
    let interrupted_at_ms = now_ms();
    let mut interrupted = None;
    {
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get_mut(session_id) else {
            return;
        };
        for worker in &mut session.workers {
            if worker.state == "working" {
                worker.state = "ready".to_string();
            }
        }
        let turn_id = session
            .active_turn_id
            .clone()
            .or_else(|| session.pending_turn_id.clone());
        if let Some(turn_id) = turn_id.as_deref() {
            if let Some(turn) = session.turns.iter_mut().find(|turn| {
                turn.turn_id == turn_id && turn.final_answer.is_none() && turn.completion.is_none()
            }) {
                turn.state = "interrupted".to_string();
                turn.interrupted_at_ms.get_or_insert(interrupted_at_ms);
                interrupted = Some(turn.clone());
            }
        }
        // Materialize accepted-but-unstarted input as interrupted history,
        // as a MEM switch does: the words stay readable, nothing executes.
        let queued = session.message_queue.projection().items.clone();
        drop(sessions);
        for item in &queued {
            let _ = append_interrupted_queued_message_history(state, session_id, item);
        }
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get_mut(session_id) else {
            return;
        };
        session
            .message_queue
            .block_continuation(MessageQueueBlockReason::SessionStopped);
        session.active_turn_id = None;
        session.cancelling_turn_id = None;
        session.pending_turn_id = None;
        session.pending_unconsumed_supplements.clear();
        session.pending_work_instruction_turn = None;
        // Work that was cut is recorded as interrupted, not as ready, so
        // the stored state says so and a later restore keeps every cut turn
        // interrupted in history.
        session.state = if interrupted.is_some() {
            "interrupted".to_string()
        } else {
            aggregate_web_session_state(&session.workers, "ready")
        };
    }
    let _ = persist_message_queue(state, session_id);
    let _ = persist_web_session(state, session_id);
    if let Some(turn) = interrupted {
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.to_string(),
                turn,
            },
        );
    }
    publish_restored_session(state, session_id, false);
    publish_message_queue(state, session_id);
}

/// Closes the external gate of an archived member and republishes its
/// external-input projection, so a client already connected sees the gate
/// closed in this edit (not only on its next Hello) and the settled row
/// published right after carries the same bits. Called only after the
/// manifest is saved (the manifest itself already refuses every input for
/// an archived member), so a failed save never leaves a gate closed.
fn close_admission(state: &AppState, session_id: &str) {
    state.external_access.close_and_project(state, session_id);
}

/// Active (non-archived) member count after a hypothetical edit: the
/// members removed from the active list are dropped and every addition
/// (built-in and team-defined together) is added. Saturates instead of
/// wrapping, so a huge count can only fail the cap.
fn active_after(group: &SessionGroup, add_total: u64, remove: &[String]) -> usize {
    let before = group.active_members().count();
    let removed = group
        .members
        .iter()
        .filter(|member| !member.archived && remove.contains(&member.session_id))
        .count();
    let added = usize::try_from(add_total).unwrap_or(usize::MAX);
    before.saturating_sub(removed).saturating_add(added)
}

/// Creates a team with its admin and the requested members, all-or-nothing:
/// every Agent is created, the manifest is written once, then rows are
/// projected and published. A failure anywhere discards the Agents.
pub(super) fn create_team(
    state: &AppState,
    name: String,
    members: SessionGroupCreateMembers,
    roles: Option<serde_json::Value>,
    prompts: Option<serde_json::Value>,
    workspace_dir: Option<String>,
    request_id: &str,
) -> Result<WireEvent, String> {
    if members.admin != 0 {
        return Err("session_group_admin_count_fixed".into());
    }
    // A team's own roles take their first members through `roles[].count`
    // only: an explicit `members.custom` at creation is refused rather than
    // silently read as an addition.
    if members.has_custom() {
        return Err("session_group_role_invalid".into());
    }
    // The team-defined roles are judged before anything exists: structure,
    // their count, each name and duty, the member count of each role, and
    // the uniqueness of their names. A refusal here has touched no state.
    let mut roles = parse_session_group_custom_roles(roles)?;
    // The prompts are judged before anything exists: structure, per-field
    // size and content, the total (the team-defined roles' guidance
    // included), and no prompt for a role without a member. A refusal here
    // has touched no state.
    let prompts = SessionGroupCreatePrompts::validate_creation(prompts, &members, &mut roles)?;
    // The initial directory is judged by the single Agent's rule (absolute,
    // existing, a directory; unregistered is fine) before any member is
    // created, and resolved to its canonical text once. Absent means the
    // runtime's default; an explicit blank is a relative path and refused
    // like one, so "cleared" is sent as absent. A canonical path that is
    // not UTF-8 is refused rather than re-pointed through a lossy string.
    let workspace_dir = match workspace_dir {
        Some(path) => Some(
            state
                .template
                .resolve_workspace(Some(&path))?
                .to_str()
                .ok_or_else(|| "workspace_not_supported".to_string())?
                .to_string(),
        ),
        None => None,
    };
    let _edit = state
        .team_edit_gate
        .lock()
        .map_err(|_| "team_edit_gate_poisoned".to_string())?;
    let mut groups = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .session_groups
        .clone();
    if groups.len() >= MAX_SESSION_GROUPS {
        return Err("session_group_limit_reached".into());
    }
    let name = normalize_session_group_name(&name)?;
    ensure_unique_session_group_name(&groups, &name, None)?;
    // The cap is judged on the result: the admin, the built-in roles'
    // members and every team-defined role's members together.
    let custom_total = roles.iter().fold(0usize, |total, role| {
        total.saturating_add(role.count as usize)
    });
    if 1usize
        .saturating_add(members.total() as usize)
        .saturating_add(custom_total)
        > MAX_TEAM_ACTIVE_MEMBERS
    {
        return Err("session_group_role_limit".into());
    }
    let mut draft = new_session_group(unique_web_id("session_group"), name);
    // Each team-defined role gets a stable id of its own; the manifest is
    // the authority for it from here on (never reused, never edited).
    draft.roles = roles
        .iter()
        .map(|role| TeamCustomRole {
            id: unique_web_id("team_role"),
            name: role.name.clone(),
            duty: role.duty.clone(),
        })
        .collect();
    // A team that defines roles of its own is the newer record version from
    // the moment it exists, so what clients read right after creation and
    // what a restart reads are the same.
    draft.version = Some(draft.stored_version());
    // The team's shared prompt is the one the team has carried so far, in
    // the manifest and under its budget like every later edit of it.
    if let Some(prompts) = prompts.as_ref() {
        draft.system_prompt = prompts.team_system.clone();
    }
    // Creating a member Agent requires its team to exist in the in-memory
    // manifest (`create_session_in_group` checks it). The draft is
    // registered there first as a draft (never listed or published), on
    // disk only after every Agent exists, and taken back out if anything
    // fails.
    draft.draft = true;
    state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .session_groups
        .push(draft.clone());
    let unregister_draft = |state: &AppState, id: &str| {
        if let Ok(mut mem) = state.mem.lock() {
            mem.session_groups.retain(|group| group.id != id);
        }
    };
    let plan = [
        (TeamRole::Admin, 1u32),
        (TeamRole::Aesthetic, members.aesthetic),
        (TeamRole::Worker, members.worker),
        (TeamRole::Quality, members.quality),
    ];
    let mut created: Vec<TeamMember> = Vec::new();
    for (role, count) in plan {
        for _ in 0..count {
            let key = TeamRoleKey::builtin(role);
            let index = draft.allocate_index(&key);
            let initial = prompts
                .as_ref()
                .map(|prompts| SessionInitialPrompts {
                    user_system: prompts.roles.get(role).user_system.clone(),
                    role_system: prompts.roles.get(role).role_system.clone(),
                })
                .unwrap_or_default();
            match create_member_agent(
                state,
                &draft.id,
                &key,
                role.display_name(),
                index,
                initial,
                workspace_dir.clone(),
            ) {
                Ok(member) => created.push(member),
                Err(error) => {
                    discard_created_members(state, &created);
                    unregister_draft(state, &draft.id);
                    return Err(error);
                }
            }
        }
    }
    // The team-defined roles' members come after the built-in ones, in
    // definition order. The role's work guidance is copied once, here, into
    // each member's own Agent prompt: it never enters the manifest, the
    // roster or a role prompt.
    let custom_plan: Vec<(TeamRoleKey, String, String, u32)> = draft
        .roles
        .iter()
        .zip(roles.iter())
        .map(|(role, input)| {
            (
                TeamRoleKey::custom(&role.id),
                role.name.clone(),
                input.guidance.clone(),
                input.count,
            )
        })
        .collect();
    for (key, role_label, guidance, count) in custom_plan {
        for _ in 0..count {
            let index = draft.allocate_index(&key);
            let initial = SessionInitialPrompts {
                user_system: guidance.clone(),
                role_system: String::new(),
            };
            match create_member_agent(
                state,
                &draft.id,
                &key,
                &role_label,
                index,
                initial,
                workspace_dir.clone(),
            ) {
                Ok(member) => created.push(member),
                Err(error) => {
                    discard_created_members(state, &created);
                    unregister_draft(state, &draft.id);
                    return Err(error);
                }
            }
        }
    }
    draft.members = created.clone();
    draft.draft = false;
    let admin_session_id = draft
        .admin()
        .map(|member| member.session_id.clone())
        .ok_or("session_group_admin_missing")?;
    // Replace the in-memory draft with the full one and persist once.
    groups.push(draft.clone());
    if let Err(error) = save_manifest_and_project(state, groups, &[&draft.id]) {
        discard_created_members(state, &created);
        unregister_draft(state, &draft.id);
        return Err(error);
    }
    drop(_edit);
    ensure_mailboxes(state, &draft.id);
    let _ = sync_team_rosters(state, &group_members(state, &draft.id));
    publish_groups(state);
    for member in &created {
        publish_restored_session(state, &member.session_id, false);
    }
    Ok(WireEvent::SessionGroupCreated {
        group_id: draft.id,
        admin_session_id,
        request_id: request_id.to_string(),
    })
}

/// Confirms, once, the role mapping of a pre-roles team. Nothing on disk
/// changes for the team before the whole mapping validates; the manifest is
/// written first and the Session files follow, so an interrupted confirm is
/// healed from the manifest on the next start.
pub(super) fn confirm_roles(
    state: &AppState,
    group_id: &str,
    mapping: Vec<SessionGroupRoleMapping>,
    version: u32,
    create_admin: bool,
    request_id: &str,
) -> Result<WireEvent, String> {
    let _edit = state
        .team_edit_gate
        .lock()
        .map_err(|_| "team_edit_gate_poisoned".to_string())?;
    let mut groups = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .session_groups
        .clone();
    let group = groups
        .iter()
        .find(|group| group.id == group_id)
        .ok_or("session_group_not_found")?
        .clone();
    if group.unsupported_version.is_some() {
        return Err("session_group_version_unsupported".into());
    }
    if group.members_unverified {
        return Err("session_group_store_unverified".into());
    }
    if !group.migration_required() || version != 1 {
        return Err("session_group_roles_conflict".into());
    }
    let invalid = |reason: &str| format!("session_group_roles_invalid:{reason}");
    let members = group.members.clone();
    if members.is_empty() && !create_admin {
        return Err("session_group_roles_empty".into());
    }
    if !members.is_empty() && create_admin {
        return Err(invalid("create_admin_on_nonempty_team"));
    }
    let mut seen = BTreeSet::new();
    let mut admins = 0usize;
    for entry in &mapping {
        if !members
            .iter()
            .any(|member| member.session_id == entry.session_id)
        {
            return Err(invalid("unknown_member"));
        }
        if !seen.insert(entry.session_id.as_str()) {
            return Err(invalid("member_twice"));
        }
        if entry.role == TeamRole::Admin {
            admins += 1;
        }
    }
    if !members.is_empty() {
        if admins != 1 {
            return Err(invalid("admin_count"));
        }
        if seen.len() != members.len() {
            return Err(invalid("member_missing"));
        }
    }
    // The mapped team on a draft: indexes follow the mapping order.
    let mut mapped = SessionGroup {
        id: group.id.clone(),
        name: group.name.clone(),
        version: Some(SESSION_GROUP_VERSION),
        members: Vec::new(),
        // A team from before roles never carries a team-defined role.
        roles: Vec::new(),
        next_index: crate::session_groups::empty_next_index(),
        system_prompt: group.system_prompt.clone(),
        legacy: None,
        unsupported_version: None,
        members_unverified: false,
        draft: false,
    };
    let mut renames: Vec<(String, String)> = Vec::new();
    for entry in &mapping {
        let key = TeamRoleKey::builtin(entry.role);
        let index = mapped.allocate_index(&key);
        let name = member_name(entry.role.display_name(), index);
        // Member names are unique inside the team only (independent Agents
        // and other teams are another domain and never block the mapping);
        // every index is allocated once, so the mapping cannot repeat a name.
        mapped.members.push(TeamMember {
            session_id: entry.session_id.clone(),
            display_name: Some(name.clone()),
            role: Some(key),
            index: Some(index),
            role_name: Some(entry.role.display_name().to_string()),
            archived: false,
        });
        renames.push((entry.session_id.clone(), name));
    }
    // A legacy team without members: build its admin in the same step so
    // the team is never left migrated but empty.
    let mut created: Vec<TeamMember> = Vec::new();
    if members.is_empty() && create_admin {
        let key = TeamRoleKey::builtin(TeamRole::Admin);
        let index = mapped.allocate_index(&key);
        // A later admin (roles confirmation) or member (edit) gets no
        // creation prompts: those are set once, when the team is created.
        match create_member_agent(
            state,
            group_id,
            &key,
            TeamRole::Admin.display_name(),
            index,
            SessionInitialPrompts::default(),
            None,
        ) {
            Ok(member) => {
                mapped.members.push(member.clone());
                created.push(member);
            }
            Err(error) => return Err(error),
        }
    }
    // Manifest first (the authority), then the Session files. An interrupted
    // confirm is healed from the manifest on the next start.
    {
        let slot = groups
            .iter_mut()
            .find(|candidate| candidate.id == group_id)
            .expect("group present");
        *slot = mapped.clone();
    }
    if let Err(error) = save_manifest_and_project(state, groups, &[group_id]) {
        discard_created_members(state, &created);
        return Err(error);
    }
    drop(_edit);
    let store = current_session_store(state)?;
    for (session_id, name) in &renames {
        if let Ok(Some(mut stored)) = store.load_session(session_id) {
            stored.display_name = name.clone();
            if let Err(error) = store.upsert_session(&stored) {
                eprintln!(
                    "[timem_web_warning] session_team_rename_write_failed session_id={session_id:?} reason={error}"
                );
            }
        }
    }
    drop(store);
    // Members that were frozen (no worker) start working now.
    let mut failed_starts = 0usize;
    for member in &mapped.members {
        let has_worker = state
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .get(&member.session_id)
                    .is_some_and(|session| !session.workers.is_empty())
            })
            .unwrap_or(true);
        if !has_worker {
            let current_dir = state
                .sessions
                .lock()
                .ok()
                .and_then(|sessions| {
                    sessions
                        .get(&member.session_id)
                        .map(|session| PathBuf::from(&session.current_dir))
                })
                .unwrap_or_else(|| state.template.current_dir.clone());
            // The mapping is committed (manifest and rows) before this
            // point: a member whose worker cannot start now is still a
            // member, read-only until a start restores it. Reported as a
            // diagnostic with a recovery path, never as a failed confirm
            // that would invite the user to map the team again.
            if let Err(error) = create_context_with_worker(
                state,
                &member.session_id,
                current_dir,
                member.display_name.clone(),
                None,
                true,
            ) {
                eprintln!(
                    "[timem_web_warning] session_group_member_start_failed session_id={:?} reason={error}",
                    member.session_id
                );
                state.runtime_log.record(
                    "session_group_member_start_failed",
                    json!({
                        "session_id": member.session_id,
                        "group_id": group_id,
                        "reason": error,
                        "action": "restart_to_restore",
                    }),
                );
                failed_starts += 1;
                continue;
            }
            // The context snapshot a gated restore left in place is consumed
            // now that a worker exists to receive it.
            if let Err(error) = restore_prompt_context_snapshot(state, &member.session_id) {
                eprintln!(
                    "[timem_web_warning] prompt_context_restore_degraded session_id={:?} reason={error}",
                    member.session_id
                );
            }
        }
    }
    ensure_mailboxes(state, group_id);
    let _ = sync_team_rosters(state, &group_members(state, group_id));
    publish_groups(state);
    // The rows showed no open channel while frozen; republish their
    // external input from the table first, so the rows republished right
    // after carry a listener that kept running, or the saved General flag.
    state
        .external_access
        .reproject(state, &group_members(state, group_id));
    publish_restored_members(state, group_id);
    Ok(WireEvent::SessionGroupRolesConfirmed {
        group_id: group_id.to_string(),
        request_id: request_id.to_string(),
        // Committed regardless; `members_not_started` tells the client how
        // many members are read-only until a restart restores them.
        members_not_started: (failed_starts > 0).then_some(failed_starts as u32),
    })
}

/// Re-publishes every member of the team so clients see names, roles and
/// the lifted block in one step.
fn publish_restored_members(state: &AppState, group_id: &str) {
    for session_id in group_members(state, group_id) {
        publish_restored_session(state, &session_id, false);
    }
}

/// One mixed add/remove, all-or-nothing. Validated whole, then every new
/// Agent is created, the manifest is written once, and only then the
/// removed members stop working, rows are projected, the roster is synced
/// and the admin is told. A failure before the save discards the new
/// Agents and changes nothing; the admin notice is reported in the result.
pub(super) fn member_update(
    state: &AppState,
    group_id: &str,
    add: SessionGroupMemberAdd,
    remove: Vec<String>,
    roles: Option<SessionGroupRolesEdit>,
    request_id: &str,
) -> Result<WireEvent, String> {
    let _edit = state
        .team_edit_gate
        .lock()
        .map_err(|_| "team_edit_gate_poisoned".to_string())?;
    let mut groups = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .session_groups
        .clone();
    let group = groups
        .iter()
        .find(|group| group.id == group_id)
        .ok_or("session_group_not_found")?
        .clone();
    if group.unsupported_version.is_some() {
        return Err("session_group_version_unsupported".into());
    }
    if group.migration_required() {
        return Err("session_team_migration_required".into());
    }
    // The team-defined-role additions are judged whole before anything
    // exists: the shape and counts of `custom` first, then each id against
    // this team's own roles. A role defined in this very edit takes its
    // members through its own `count`, never through `add.custom` (its id
    // does not exist yet). A refusal here has touched no state.
    let custom = add.parse_custom()?;
    let custom_total = custom
        .values()
        .fold(0u64, |total, count| total.saturating_add(*count));
    for role_id in custom.keys() {
        if !group.roles.iter().any(|role| &role.id == role_id) {
            return Err("session_group_role_unknown".into());
        }
    }
    let admin = group.admin().map(|member| member.session_id.clone());
    if add.admin > 1 || (add.admin == 1 && admin.is_some()) {
        return Err("session_group_admin_count_fixed".into());
    }
    let mut seen = BTreeSet::new();
    for session_id in &remove {
        if !seen.insert(session_id.as_str()) {
            return Err("session_group_member_unknown".into());
        }
        let Some(member) = group.member(session_id) else {
            return Err("session_group_member_unknown".into());
        };
        if member.archived {
            return Err("session_group_member_already_archived".into());
        }
        if Some(session_id) == admin.as_ref() {
            return Err("session_group_admin_immutable".into());
        }
    }
    // The role edits are judged whole against the team as it is now, with
    // the members this edit archives already gone: structure, every text,
    // the role budget, every id, and that no removed role keeps an active
    // member. A refusal here has touched no state.
    let roles = roles.unwrap_or_default();
    let (role_creates, role_updates, role_removes) =
        validate_session_group_roles_edit(&roles, &group, &remove)?;
    // A role removed in this very submission can take no member: adding one
    // through `add.custom` would leave an active member pointing at a role
    // the team no longer defines. Refused, whole, like a role that keeps an
    // active member.
    for role_id in custom.keys() {
        if role_removes.contains(role_id) {
            return Err("session_group_role_in_use".into());
        }
    }
    let roles_changed =
        !role_creates.is_empty() || !role_updates.is_empty() || !role_removes.is_empty();
    let mut role_creates = role_creates;
    // The creation's guidance rule: each text judged by the Agent prompt
    // rules (blank kept as none), the whole edit within the creation budget.
    for role in role_creates.iter_mut() {
        normalize_create_prompt_text(&mut role.guidance)?;
    }
    let guidance_total = role_creates
        .iter()
        .map(|role| role.guidance.len())
        .sum::<usize>();
    if guidance_total > SESSION_GROUP_CREATE_PROMPTS_TOTAL_MAX_BYTES {
        return Err("session_group_create_prompt_total_too_large".into());
    }
    let created_total = role_creates.iter().fold(0u64, |total, role| {
        total.saturating_add(u64::from(role.count))
    });
    let add_total = u64::from(add.builtin_total())
        .saturating_add(custom_total)
        .saturating_add(created_total);
    if add_total == 0 && remove.is_empty() && !roles_changed {
        return Err("session_group_member_update_empty".into());
    }
    // The duties total is judged on the result: the roles that stay carry
    // their new or current duty, the created ones theirs.
    let duties_after = group
        .roles
        .iter()
        .filter(|role| !role_removes.contains(&role.id))
        .map(|role| {
            role_updates
                .iter()
                .find(|update| update.id == role.id)
                .and_then(|update| update.duty.as_deref())
                .unwrap_or(role.duty.as_str())
                .len()
        })
        .sum::<usize>()
        + role_creates
            .iter()
            .map(|role| role.duty.len())
            .sum::<usize>();
    if duties_after > MAX_TEAM_CUSTOM_ROLE_DUTIES_TOTAL_BYTES {
        return Err("session_group_role_duty_too_long".into());
    }
    // The cap is judged on the result; a team already above it may shed
    // members, but any add must land the team back under the cap.
    let after = active_after(&group, add_total, &remove);
    if add_total > 0 && after > MAX_TEAM_ACTIVE_MEMBERS {
        return Err("session_group_role_limit".into());
    }
    let mut draft = group.clone();
    // The role definitions change on the draft first, so every member this
    // edit creates is created against the roles it will be listed under.
    // A renamed role re-labels its active members at once (their kept
    // label follows the role); an archived member's kept label never moves.
    for update in &role_updates {
        let Some(role) = draft.roles.iter_mut().find(|role| role.id == update.id) else {
            continue;
        };
        if let Some(name) = &update.name {
            role.name = name.clone();
            for member in draft.members.iter_mut() {
                if !member.archived
                    && member.role.as_ref().and_then(TeamRoleKey::custom_role_id)
                        == Some(update.id.as_str())
                {
                    member.role_name = Some(name.clone());
                }
            }
        }
        if let Some(duty) = &update.duty {
            role.duty = duty.clone();
        }
    }
    // A removed role leaves its members their key, and the label its
    // archived rows show from then on is the name the role has at this
    // moment (a rename in the same submission included). While the role
    // exists its archived members show its current name; at removal that
    // name is written on them, so the label never jumps back to an older
    // name afterwards.
    for role_id in &role_removes {
        let Some(name) = draft
            .roles
            .iter()
            .find(|role| &role.id == role_id)
            .map(|role| role.name.clone())
        else {
            continue;
        };
        for member in draft.members.iter_mut() {
            if member.role.as_ref().and_then(TeamRoleKey::custom_role_id) == Some(role_id.as_str())
            {
                member.role_name = Some(name.clone());
            }
        }
    }
    let removed_ids: Vec<String> = role_removes.clone();
    draft.roles.retain(|role| !removed_ids.contains(&role.id));
    for role in &role_creates {
        draft.roles.push(TeamCustomRole {
            id: role.id.clone(),
            name: role.name.clone(),
            duty: role.duty.clone(),
        });
    }
    // A team that has had its roles edited is written as the record version
    // that edit produced, from now on: once a team reached version 3 it is
    // never written back as 2, whether or not it still defines a role and
    // whether or not a restart happened in between.
    if roles_changed {
        draft.version = Some(draft.record_version().max(group.record_version()));
    }
    let mut created: Vec<TeamMember> = Vec::new();
    for role in TeamRole::LIST {
        let key = TeamRoleKey::builtin(role);
        for _ in 0..add.builtin(role) {
            let index = draft.allocate_index(&key);
            match create_member_agent(
                state,
                group_id,
                &key,
                role.display_name(),
                index,
                SessionInitialPrompts::default(),
                None,
            ) {
                Ok(mut member) => {
                    member.role_name = Some(role.display_name().to_string());
                    created.push(member)
                }
                Err(error) => {
                    discard_created_members(state, &created);
                    return Err(error);
                }
            }
        }
    }
    // The team-defined roles' new members come after the built-in ones, in
    // the team's own role order whatever order the request named them in.
    // They start with no work guidance: guidance is copied once, at
    // creation, and never carried by a later addition. Each takes its
    // role's next index, never a number an earlier (even archived) member
    // already used, and its product name is `<role name>-<index>`.
    // The name is the one this edit leaves the role with: a role renamed in
    // the same submission names its new members under the new name. A role
    // removed in this submission takes no member (`add.custom` against it
    // was refused), so every id here is a role the team still defines.
    let custom_targets: Vec<(String, String)> = draft
        .roles
        .iter()
        .filter(|role| custom.contains_key(&role.id))
        .map(|role| (role.id.clone(), role.name.clone()))
        .collect();
    for (role_id, role_name) in custom_targets {
        let count = custom[&role_id];
        let key = TeamRoleKey::custom(&role_id);
        for _ in 0..count {
            let index = draft.allocate_index(&key);
            match create_member_agent(
                state,
                group_id,
                &key,
                &role_name,
                index,
                SessionInitialPrompts::default(),
                None,
            ) {
                Ok(mut member) => {
                    member.role_name = Some(role_name.clone());
                    created.push(member)
                }
                Err(error) => {
                    discard_created_members(state, &created);
                    return Err(error);
                }
            }
        }
    }
    // The roles defined in this edit get their members last, in definition
    // order, each carrying its role's work guidance once into its own
    // Agent prompt, exactly as at creation.
    for role in &role_creates {
        let key = TeamRoleKey::custom(&role.id);
        for _ in 0..role.count {
            let index = draft.allocate_index(&key);
            let initial = SessionInitialPrompts {
                user_system: role.guidance.clone(),
                role_system: String::new(),
            };
            match create_member_agent(state, group_id, &key, &role.name, index, initial, None) {
                Ok(mut member) => {
                    member.role_name = Some(role.name.clone());
                    created.push(member)
                }
                Err(error) => {
                    discard_created_members(state, &created);
                    return Err(error);
                }
            }
        }
    }
    draft.members.extend(created.iter().cloned());
    for member in draft.members.iter_mut() {
        if remove.contains(&member.session_id) {
            member.archived = true;
        }
    }
    let slot = groups
        .iter_mut()
        .find(|candidate| candidate.id == group_id)
        .expect("group present");
    *slot = draft.clone();
    if let Err(error) = save_manifest_and_project(state, groups, &[group_id]) {
        discard_created_members(state, &created);
        return Err(error);
    }
    drop(_edit);
    // The rows already tell the new truth (archived, blocked input), so
    // the settled row a client receives carries both the stopped work and
    // the archive; an event that showed "working" or "active" is never sent.
    // Saved: now the side effects, none of which can undo the edit. The
    // manifest already refuses admission for an archived member; the
    // external gate and the worker follow.
    for session_id in &remove {
        close_admission(state, session_id);
        if let Err(error) = stop_work(state, session_id) {
            eprintln!(
                "[timem_web_warning] session_group_archive_stop_failed session_id={session_id:?} reason={error}"
            );
        }
        settle_archived_member(state, session_id);
        publish_semantic(
            state,
            WireEvent::SessionArchived {
                session_id: session_id.clone(),
                group_id: group_id.to_string(),
            },
        );
    }
    ensure_mailboxes(state, group_id);
    let _ = sync_team_rosters(state, &group_members(state, group_id));
    publish_groups(state);
    for member in &created {
        publish_restored_session(state, &member.session_id, false);
    }
    // The edit is on disk; a failed admin notice is reported, never a
    // reason to repeat the edit. A role edit alone (no member joined or
    // left) is not a change of team membership: the admin is not told.
    if created.is_empty() && remove.is_empty() {
        return Ok(WireEvent::SessionGroupMemberResult {
            group_id: group_id.to_string(),
            request_id: request_id.to_string(),
            notified: None,
        });
    }
    let notified = notify_admin(state, group_id, &created, &remove).is_ok();
    Ok(WireEvent::SessionGroupMemberResult {
        group_id: group_id.to_string(),
        request_id: request_id.to_string(),
        notified: (!notified).then_some(false),
    })
}

/// Tells the admin what changed, in the product's wording, only after the
/// edit succeeded. Busy: a supplement in the running Turn (existing
/// admission, no interruption); idle: a fresh Turn. A supplement Core
/// refuses (`Ok(None)`: that Turn is already closed even if the Host still
/// shows it) is NOT a delivery and opens a fresh Turn like the idle path;
/// only when that fresh Turn also fails is the notice a failure. Never
/// impersonates the user. A failure is logged, not surfaced as a failed edit.
fn notify_admin(
    state: &AppState,
    group_id: &str,
    added: &[TeamMember],
    removed: &[String],
) -> Result<(), String> {
    let admin = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        mem.session_groups
            .iter()
            .find(|group| group.id == group_id)
            .and_then(|group| group.admin())
            .map(|member| member.session_id.clone())
    };
    let Some(admin) = admin else {
        state.runtime_log.record(
            "session_group_notice_skipped_no_admin",
            json!({ "group_id": group_id }),
        );
        return Ok(());
    };
    let removed_names = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let group = mem
            .session_groups
            .iter()
            .find(|group| group.id == group_id)
            .ok_or("session_group_not_found")?;
        removed
            .iter()
            .filter_map(|session_id| {
                group
                    .member(session_id)
                    .and_then(|member| member.display_name.clone())
            })
            .collect::<Vec<_>>()
    };
    let added_names = added
        .iter()
        .filter_map(|member| member.display_name.clone())
        .collect::<Vec<_>>();
    let mut parts = Vec::new();
    if !removed_names.is_empty() {
        parts.push(format!("{} 从团队中移除", removed_names.join("、")));
    }
    if !added_names.is_empty() {
        parts.push(format!("新添加 {}", added_names.join("、")));
    }
    if parts.is_empty() {
        return Ok(());
    }
    let text = format!("您团队的成员 {}，请调整团队工作安排。", parts.join("，"));
    let turn_active = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(&admin)
                .map(|session| current_turn_id(session).is_some())
        })
        .unwrap_or(false);
    // `Ok(Some(_))`: the notice joined the running Turn as a supplement.
    // `Ok(None)`: Core refused it because that Turn is closed (the Host may
    // still project it as active while its worker winds down) — the notice
    // was NOT delivered and must open a fresh Turn, exactly like an `Err`.
    // Only a fresh Turn that also fails is a failure.
    let fresh_turn = |text: String| {
        submit_turn_with_selected_attachments_and_kind_with_mail_card(
            state,
            &admin,
            text,
            Some(&[]),
            None,
            Vec::new(),
            TEAM_NOTICE_KIND,
            None,
        )
        .map(|_| ())
    };
    let result = if turn_active {
        match try_append_turn_supplement_with_kind(
            state,
            &admin,
            text.clone(),
            Some(&[]),
            None,
            Vec::new(),
            TEAM_NOTICE_KIND,
        ) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => fresh_turn(text),
            Err(_) => fresh_turn(text),
        }
    } else {
        submit_turn_with_selected_attachments_and_kind_with_mail_card(
            state,
            &admin,
            text,
            Some(&[]),
            None,
            Vec::new(),
            TEAM_NOTICE_KIND,
            None,
        )
        .map(|_| ())
    };
    match result {
        Ok(_) => Ok(()),
        Err(error) => {
            state.runtime_log.record(
                "session_group_notice_failed",
                json!({ "group_id": group_id, "admin": admin, "reason": error }),
            );
            Err(error)
        }
    }
}
