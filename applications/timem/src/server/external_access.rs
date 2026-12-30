//! Host-owned external access settings and managed Feishu bindings.
use super::{
    authorized_api_request, current_session_store, feishu_link, feishu_process, host_is_loopback,
    stored_session_from_web_session_with_store, AppState, AuthQuery,
};
use agent_core::session_store::{ExternalAccessSettings, FeishuBinding, FeishuScope};
use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use ring::rand::SecureRandom;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Instant,
};

const MAX_GATEWAYS: usize = 16;

/// Key of one managed gateway: the Agent and the local profile it serves.
/// Several bindings of one Agent coexist; one profile serves one Agent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) session: String,
    pub(super) profile: String,
}

impl Key {
    pub(super) fn new(session: &str, profile: &str) -> Self {
        Self {
            session: session.to_owned(),
            profile: profile.to_owned(),
        }
    }
}

/// One managed connection: the task and child the Host owns for it. The task
/// is the authority: while it serves its child, the binding admits requests;
/// when the child ends, the task takes itself out of the table and records
/// why, and the entry stays only so the Agent's own state (which bindings it
/// has, which one exited) stays visible. A connection is never restarted in
/// the background: the user approves a new one from the settings panel.
pub(in crate::server) struct Binding {
    pub(in crate::server) app_id: String,
    pub(in crate::server) epoch: u64,
    pub(in crate::server) link: Option<feishu_link::Link>,
}

impl Binding {
    /// Authoritative: the task is still serving a live child.
    fn running(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(feishu_link::Link::is_running)
    }

    /// Whether this binding holds a row with a link: its App ID and its
    /// place are taken (admission and identity), whether or not a child is
    /// being served right now. A connection down for an in-place restore
    /// still holds them, so no other binding takes either meanwhile; the
    /// projection of what is live uses `running()`.
    fn listening(&self) -> bool {
        self.link.is_some()
    }
}

/// Why a saved binding has no listener. Kept apart from the hot table: the
/// tick and authorization never scan it, and it holds no token authority.
#[derive(Debug, Clone)]
struct FailureRecord {
    epoch: u64,
    reason: &'static str,
    recorded_at: Instant,
}

/// Bound on recorded failures Host-wide, the same order as the recovery plan.
/// When full, the oldest record is dropped for the new one so the map never
/// grows; the projection then shows that binding as not running without a
/// specific reason.
const MAX_RECORDED_FAILURES: usize = 4096;

/// Everything the connection table knows, under one lock. One lock, so
/// every path takes the same one and no two paths can wait on each other;
/// the lock is never held across an await. Lock order with the rest of the
/// Host: MEM → sessions → this.
#[derive(Default)]
struct RuntimeState {
    /// Live bindings only: a child or a scheduled retry. Authorization, the
    /// tick and admission read this table and nothing else.
    bindings: HashMap<Key, Binding>,
    /// Saved bindings without a listener and without retry budget.
    failures: HashMap<Key, FailureRecord>,
    /// The manual claim (settings panel "Connect"): every saved binding
    /// without a running child.
    recovery: Option<Recovery>,
    /// The automatic claim (startup/reconnect prompt): only bindings the
    /// user had connected and lost. Kept apart from `recovery` so a claim of
    /// one purpose never replaces the other's ticket.
    reconnect: Option<Recovery>,
    /// Agents whose deletion has begun. A connection attempt that lands
    /// after this point is refused and its child is killed; the set is
    /// cleared with the session table (MEM switch) and bounded by the
    /// number of Agents, since an entry is only added for an Agent that
    /// exists and is removed by `forget_deleting` when its row is gone.
    deleting: std::collections::HashSet<String>,
}

#[derive(Default)]
pub(super) struct Runtime {
    state: Mutex<RuntimeState>,
    /// Serializes settings updates across their awaits; busy means refused.
    update: Arc<tokio::sync::Mutex<()>>,
    /// Serializes CLI discovery across its awaits; busy means refused.
    discovery: tokio::sync::Mutex<()>,
    /// Test-only pause points inside a start, so a test can interleave a
    /// delete or an error between two awaits. Empty in production.
    #[cfg(test)]
    test_hooks: Mutex<TestHooks>,
}

/// What a test may hold a start at: the hook is taken once and blocks until
/// the test's sender releases it.
#[cfg(test)]
#[derive(Default)]
pub(super) struct TestHooks {
    pub(super) before_spawn: Option<tokio::sync::mpsc::Receiver<()>>,
    /// Holds the next in-place restore after its reap, before its first
    /// attempt: where a test interleaves a removal or a re-save.
    pub(super) before_restore: Option<tokio::sync::mpsc::Receiver<()>>,
    /// How many tasks waited at their registration gate: a test's bounded
    /// signal that the task is alive behind the gate, having peeked at a
    /// stream that has not ended.
    pub(super) gate_waiters: std::sync::atomic::AtomicUsize,
    pub(super) before_reaction_spawn: Option<tokio::sync::oneshot::Receiver<()>>,
    pub(super) outbound_waiters: std::sync::atomic::AtomicUsize,
}

impl Runtime {
    /// The table under its one lock. A poisoned lock reads as "no table":
    /// every caller then refuses or finds nothing, never grants.
    fn locked(&self) -> Option<std::sync::MutexGuard<'_, RuntimeState>> {
        self.state.lock().ok()
    }

    /// Take the restore's pause point, if a test armed one: the receiver
    /// the task waits on until the test releases it.
    #[cfg(test)]
    pub(super) fn take_restore_pause(&self) -> Option<tokio::sync::mpsc::Receiver<()>> {
        self.test_hooks
            .lock()
            .ok()
            .and_then(|mut hooks| hooks.before_restore.take())
    }

    /// Count one task that waited at its registration gate (tests only).
    #[cfg(test)]
    pub(super) fn note_gate_wait(&self) {
        self.test_hooks.lock().ok().inspect(|hooks| {
            hooks
                .gate_waiters
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        });
    }

    /// How many tasks have waited at their registration gate so far.
    #[cfg(test)]
    pub(super) fn gate_waiters(&self) -> usize {
        self.test_hooks.lock().ok().map_or(0, |hooks| {
            hooks
                .gate_waiters
                .load(std::sync::atomic::Ordering::Acquire)
        })
    }

    #[cfg(test)]
    pub(super) fn take_reaction_pause(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        self.test_hooks.lock().ok()?.before_reaction_spawn.take()
    }

    #[cfg(test)]
    pub(super) fn note_outbound_wait(&self) {
        if let Ok(hooks) = self.test_hooks.lock() {
            hooks
                .outbound_waiters
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        }
    }

    pub(super) fn clear(&self) {
        if let Some(mut state) = self.locked() {
            *state = RuntimeState::default();
        }
    }

    /// Close the gate of one Agent before its first irreversible deletion
    /// step, or when a team member is archived (its row stays, read-only,
    /// and the gate stays closed for good): no connection may land for it
    /// from here on. The bindings and the claim rows go now; a child that
    /// is still being started is refused at its landing and killed there.
    pub(super) fn remove(&self, id: &str) {
        let Some(mut state) = self.locked() else {
            return;
        };
        state.deleting.insert(id.to_owned());
        if let Some(plan) = state.recovery.as_mut() {
            plan.pending.retain(|key, _| key.session != id);
        }
        if let Some(plan) = state.reconnect.as_mut() {
            plan.pending.retain(|key, _| key.session != id);
        }
        state.bindings.retain(|key, _| key.session != id);
        state.failures.retain(|key, _| key.session != id);
    }

    /// Record why `key` has no listener. Never grants anything; bounded.
    /// The Agent's row is gone: drop its gate mark. A later Agent created
    /// with the same id is a different instance and starts open.
    /// Whether the deletion of an Agent has begun. A poisoned set reads as
    /// "deleting": the gate fails closed. (Production paths read the gate
    /// under the table they already hold; this is the server-level test API.)
    #[cfg(test)]
    pub(in crate::server) fn is_deleting(&self, id: &str) -> bool {
        self.locked()
            .map(|state| state.deleting.contains(id))
            .unwrap_or(true)
    }

    pub(super) fn forget_deleting(&self, id: &str) {
        if let Some(mut state) = self.locked() {
            state.deleting.remove(id);
        }
    }

    /// Close the gate of `id` (`remove`) and republish its external-input
    /// projection at once, so a client that is already connected sees the
    /// closed gate in the same edit and not only after a later Hello. The
    /// manifest already refuses every input for the member, so the row's
    /// `accepts` bit and listener count must say so now: the bindings are
    /// gone from the table, the children are killed by their drop, and the
    /// saved list stays as `total`. Locks: MEM → sessions → table, the
    /// Host's order; a poisoned lock leaves the stale row for the next
    /// Hello, which recomputes from the table.
    pub(super) fn close_and_project(&self, state: &AppState, id: &str) {
        self.remove(id);
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(table) = self.locked() else {
            return;
        };
        if let Some(session) = sessions.get_mut(id) {
            project_input(state, session, &table, *live_epoch);
        }
    }

    /// Recompute and publish the external-input projection of the listed
    /// rows from the table, for an edit that unfreezes them (a roles
    /// confirmation): the rows showed no open channel while frozen and
    /// must not wait for the next listener event to tell the truth. The
    /// lock order is the Host's (MEM → sessions → table); a poisoned lock
    /// leaves the row to its next Hello.
    pub(super) fn reproject(&self, state: &AppState, ids: &[String]) {
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(table) = self.locked() else {
            return;
        };
        for id in ids {
            if let Some(session) = sessions.get_mut(id) {
                project_input(state, session, &table, *live_epoch);
            }
        }
    }

    /// Record under a table the caller already holds (the tick and the
    /// failure write-back both hold it through their check and write).
    fn record_failure_in(state: &mut RuntimeState, key: Key, record: FailureRecord) {
        let failures = &mut state.failures;
        if !failures.contains_key(&key) && failures.len() >= MAX_RECORDED_FAILURES {
            // Keep the map bounded: the oldest record makes room.
            if let Some(oldest) = failures
                .iter()
                .min_by_key(|(_, r)| r.recorded_at)
                .map(|(k, _)| k.clone())
            {
                failures.remove(&oldest);
            }
        }
        failures.insert(key, record);
    }

    fn failure_reason(state: &RuntimeState, key: &Key, epoch: u64) -> Option<&'static str> {
        state
            .failures
            .get(key)
            .filter(|r| r.epoch == epoch)
            .map(|r| r.reason)
    }

    /// The gateway of one binding of an Agent, when it is running under this
    /// MEM epoch.
    pub(super) fn running_binding(&self, id: &str, profile: &str, epoch: u64) -> bool {
        self.locked().is_some_and(|mut state| {
            state
                .bindings
                .get_mut(&Key::new(id, profile))
                .is_some_and(|b| b.epoch == epoch && b.running())
        })
    }

    /// The failure code of one binding of an Agent under this epoch: the
    /// reason its task ended with when the row is retired (a gateway exit,
    /// or what ended its restore), else the exit itself for a connection
    /// that is down for a restore, else a recorded start failure.
    pub(super) fn binding_failure(
        &self,
        id: &str,
        profile: &str,
        epoch: u64,
    ) -> Option<&'static str> {
        let key = Key::new(id, profile);
        // An entry under this epoch: its child decides (a live one shows no
        // failure). No entry: the recorded failure of this epoch, if any.
        self.locked().and_then(|state| {
            // A row of this epoch whose link was retired carries the reason
            // its task ended with (the exit, or what ended its restore);
            // a row still holding a link that is not running is a
            // connection down for a restore, shown as the exit it is.
            let recorded = Self::failure_reason(&state, &key, epoch);
            match state.bindings.get(&key).filter(|b| b.epoch == epoch) {
                Some(binding) if !binding.running() => recorded.or(Some("feishu_gateway_exited")),
                _ => recorded,
            }
        })
    }

    // A managed request names exactly one binding by its key; the epoch is
    // the one it was admitted under.
    fn with_key<T>(&self, key: &Key, epoch: u64, f: impl FnOnce(&Binding) -> T) -> Option<T> {
        let mut state = self.locked()?;
        let binding = state.bindings.get_mut(key).filter(|b| b.epoch == epoch)?;
        binding.running().then(|| f(binding))
    }

    #[cfg(test)]
    pub(super) fn allows_key(&self, key: &Key, epoch: u64) -> bool {
        self.with_key(key, epoch, |_| ()).is_some()
    }

    pub(super) fn allows_link(&self, key: &Key, epoch: u64, link_id: u64) -> bool {
        self.with_key(key, epoch, |binding| {
            binding.link.as_ref().is_some_and(|l| l.id() == link_id)
        }) == Some(true)
    }

    /// Outbound CLI creation and revocation contend on the same table lock.
    /// A send already started before removal cannot be recalled.
    pub(super) fn spawn_outbound(
        &self,
        key: &Key,
        epoch: u64,
        link_id: u64,
        command: &mut tokio::process::Command,
    ) -> Result<tokio::process::Child, &'static str> {
        let table = self.locked().ok_or("external_access_disabled")?;
        let binding = table
            .bindings
            .get(key)
            .filter(|b| {
                b.epoch == epoch && b.link.as_ref().is_some_and(|link| link.id() == link_id)
            })
            .ok_or("external_access_disabled")?;
        if !binding.running() {
            return Err("feishu_gateway_restoring");
        }
        command.spawn().map_err(|_| "feishu_cli_unavailable")
    }

    /// Close the running gate as soon as the stream is known to have ended,
    /// even if the consumer process itself has not exited. Serialize with
    /// outbound launches; the exact row remains owned for in-place recovery.
    pub(super) fn mark_link_down(&self, key: &Key, epoch: u64, link_id: u64) {
        if let Some(table) = self.locked() {
            if let Some(link) = table
                .bindings
                .get(key)
                .filter(|b| b.epoch == epoch)
                .and_then(|b| b.link.as_ref())
                .filter(|l| l.id() == link_id)
            {
                link.mark_down();
            }
        }
    }

    /// A transient child exit keeps the row and its in-flight requests.
    pub(super) fn holds_link(&self, key: &Key, epoch: u64, link_id: u64) -> bool {
        self.locked().is_some_and(|state| {
            state.bindings.get(key).is_some_and(|b| {
                b.epoch == epoch && b.link.as_ref().is_some_and(|link| link.id() == link_id)
            })
        })
    }

    #[cfg(test)]
    pub(super) fn holds_key(&self, key: &Key, epoch: u64) -> bool {
        self.locked().is_some_and(|state| {
            state
                .bindings
                .get(key)
                .is_some_and(|b| b.epoch == epoch && b.listening())
        })
    }

    /// The task of `key` ended: take its connection out and record why,
    /// unless the row is gone or now belongs to a newer connection. The
    /// Agent's `accepts_external_input` is recomputed from its other
    /// bindings and General API. Lock order MEM → sessions → bindings, the
    /// one the adoption uses; the link is dropped outside every lock.
    /// Whether the task of `key` may restore the connection that just
    /// ended under it: the MEM epoch is unchanged, the Agent is not being
    /// deleted, it still saves `profile` with exactly `app_id` and still
    /// keeps the reconnect intent, and the row under `key` is still the
    /// one this task holds (`link_id`). A user's explicit start that
    /// replaced the row, a re-save, a removal or a MEM switch all end the
    /// restore here; nothing is granted that the user did not approve.
    pub(super) fn restart_allowed(
        &self,
        state: &AppState,
        key: &Key,
        epoch: u64,
        link_id: u64,
        app_id: &str,
    ) -> bool {
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return false;
        };
        let Ok(sessions) = state.sessions.lock() else {
            return false;
        };
        let Some(table) = self.locked() else {
            return false;
        };
        Self::restart_allowed_in(&table, &sessions, key, epoch, link_id, *live_epoch, app_id)
    }

    /// The same decision under a table and a session table the caller
    /// already holds (the restore's spawn guard).
    fn restart_allowed_in(
        table: &RuntimeState,
        sessions: &std::collections::BTreeMap<String, super::WebSession>,
        key: &Key,
        epoch: u64,
        link_id: u64,
        live_epoch: u64,
        app_id: &str,
    ) -> bool {
        if live_epoch != epoch || table.deleting.contains(&key.session) {
            return false;
        }
        let Some(session) = sessions.get(&key.session) else {
            return false;
        };
        // A frozen member (archived, or marked by an archive that is still
        // committing) is offered no replacement either: its saved reconnect
        // intent is not a licence to start a listener it may not use. The
        // same check guards the spawn and the ready re-check of a restore,
        // so a freeze that lands between them refuses the second one too.
        if frozen_failure(session).is_some()
            || !session.external_access.reconnect_requested(&key.profile)
        {
            return false;
        }
        // The row must still be this task's: a restore never lands in a row
        // a user's explicit start (or a re-save) now owns.
        table.bindings.get(key).is_some_and(|binding| {
            binding.epoch == epoch
                && binding.link.as_ref().is_some_and(|link| {
                    link.id() == link_id
                        && saved_binding_matches(session, &key.profile, app_id, link.audience())
                })
        })
    }

    /// Recompute and publish the Agent's external-input projection for the
    /// row `key` while the task still holds it (`link_id`): a connection
    /// that is down for a restore shows as down at once, and as up again
    /// once its replacement is served, without waiting for the retirement
    /// of the row. A row that is no longer this task's publishes nothing.
    pub(super) fn publish(&self, state: &AppState, key: &Key, epoch: u64, link_id: u64) {
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(table) = self.locked() else {
            return;
        };
        if !table
            .bindings
            .get(key)
            .is_some_and(|b| b.epoch == epoch && b.link.as_ref().is_some_and(|l| l.id() == link_id))
        {
            return;
        }
        if *live_epoch == epoch {
            if let Some(session) = sessions.get_mut(&key.session) {
                project_input(state, session, &table, epoch);
            }
        }
    }

    /// The spawn guard of an in-place restore, for `feishu_link::spawn_ready`
    /// to call after its last await: MEM → sessions → table are taken in the
    /// Host's order, the restore gate and the admission are read under them
    /// (the same App ID must not have been bound elsewhere while the
    /// connection was down, and the Host must still have room), and the
    /// child is spawned while they are still held — so a delete, a MEM
    /// switch or a re-save that landed meanwhile refuses it.
    pub(super) fn spawn_replacement<'a>(
        state: &'a AppState,
        key: &Key,
        epoch: u64,
        link_id: u64,
        app_id: &str,
    ) -> impl FnOnce(&mut tokio::process::Command) -> Result<tokio::process::Child, &'static str> + 'a
    {
        let key = key.clone();
        let app_id = app_id.to_owned();
        move |command: &mut tokio::process::Command| {
            // Locks: MEM → sessions → table, held for the check and the
            // synchronous spawn only (no await).
            let live_epoch = state
                .mem_epoch
                .read()
                .map_err(|_| "external_access_unavailable")?;
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "external_access_unavailable")?;
            let table = state
                .external_access
                .locked()
                .ok_or("external_access_unavailable")?;
            if !Self::restart_allowed_in(
                &table,
                &sessions,
                &key,
                epoch,
                link_id,
                *live_epoch,
                &app_id,
            ) {
                return Err("external_access_conflict");
            }
            // The row being replaced keeps its App ID and its place (it is
            // why no other binding took either while the connection was
            // down), so it is not counted against itself.
            if let Some(reason) = admission_failure_excluding(&table.bindings, &key, &app_id) {
                return Err(reason);
            }
            command.spawn().map_err(|_| "feishu_gateway_unavailable")
        }
    }

    pub(super) fn retire_link(
        &self,
        state: &AppState,
        key: &Key,
        epoch: u64,
        link_id: u64,
        reason: &'static str,
    ) {
        // Locks: MEM → sessions → table, the order every writer uses. The
        // dead link is taken out under the table and dropped (which aborts
        // its finished task and kills the process group) outside every lock.
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(mut table) = self.locked() else {
            return;
        };
        let dead = match table.bindings.get_mut(key) {
            Some(binding)
                if binding.epoch == epoch
                    && binding.link.as_ref().is_some_and(|l| l.id() == link_id) =>
            {
                let link = binding.link.take();
                Self::record_failure_in(
                    &mut table,
                    key.clone(),
                    FailureRecord {
                        epoch,
                        reason,
                        recorded_at: Instant::now(),
                    },
                );
                link
            }
            _ => None,
        };
        let Some(dead) = dead else {
            return;
        };
        if *live_epoch == epoch {
            if let Some(session) = sessions.get_mut(&key.session) {
                project_input(state, session, &table, *live_epoch);
            }
        }
        drop(table);
        drop(sessions);
        drop(live_epoch);
        // Aborts the task (already finished) and kills the process group.
        drop(dead);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    mem_epoch: u64,
    /// Three states: absent (keep the saved flag), `null` (inherit the
    /// Host default, written as `None`), or `true`/`false` (explicit).
    #[serde(default, deserialize_with = "present_option_bool")]
    general_enabled: Option<Option<bool>>,
    general_attachments_enabled: Option<bool>,
    /// Legacy single-binding field: present (possibly `null`) when a legacy
    /// client describes the whole binding list with it. A multi-binding
    /// client omits the field entirely.
    #[serde(default, deserialize_with = "present_option")]
    feishu_profile: Option<Option<String>>,
    /// Multi-binding field: the complete list, order preserved. A client that
    /// sends it must not send `feishu_profile`.
    #[serde(default)]
    feishu_profiles: Option<Vec<String>>,
    feishu_scopes: Option<Vec<ScopeEdit>>,
    /// Opt-in: after the save lands, start every binding this PUT adds or
    /// whose scope it changes (never an unchanged one). Absent or `false`
    /// is the legacy save-only PUT, unchanged.
    #[serde(default)]
    save_and_connect: bool,
    /// Under `save_and_connect`: the App ID the user saw for every start
    /// target, keyed by profile name. The Host refuses to save or start a
    /// bot whose current identity is not the one shown on screen.
    #[serde(default)]
    expected_app_ids: Option<HashMap<String, String>>,
    previous: Previous,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    general_attachments_enabled: Option<bool>,
    general_enabled: Option<bool>,
    feishu_profile: Option<String>,
    /// Present when the client knows the multi-binding shape; its absence
    /// marks a legacy client whose picture of the settings is incomplete.
    #[serde(default)]
    feishu_profiles: Option<Vec<String>>,
    feishu_scopes: Option<Vec<ScopeEntry>>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ScopeEntry {
    profile: String,
    scope: FeishuScope,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopeEdit {
    profile: String,
    scope: FeishuScope,
    #[serde(default)]
    confirm_group: bool,
}

fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

/// The wire shape of a saved audience: `private_only`, one group as
/// `private_and_group{chat_id,group_name?}`, two or more as
/// `private_and_groups{chat_ids,group_names?}`. IDs are authority and come
/// from the saved scope; names are presentation, one per saved ID the Host
/// verified a name for.
fn scope_projection(binding: &FeishuBinding) -> Value {
    let mut scope = json!(binding.scope);
    match &binding.scope {
        FeishuScope::PrivateOnly => {}
        FeishuScope::PrivateAndGroup { chat_id } => {
            if let Some(name) = binding.name_of(chat_id) {
                scope["group_name"] = json!(name);
            }
        }
        FeishuScope::PrivateAndGroups { chat_ids } => {
            let names: serde_json::Map<String, Value> = chat_ids
                .iter()
                .filter_map(|id| binding.name_of(id).map(|name| (id.clone(), json!(name))))
                .collect();
            if !names.is_empty() {
                scope["group_names"] = Value::Object(names);
            }
        }
    }
    scope
}

/// Parse a wire scope (a client's draft, a `previous` entry, a recovery
/// echo). Names are never read: the shape carries IDs only, and an unknown
/// field, a duplicate or a malformed ID is refused by the type itself.
fn projected_scope(scope: &Value) -> Option<FeishuScope> {
    match scope["mode"].as_str()? {
        "private_only" => Some(FeishuScope::PrivateOnly),
        "private_and_group" => Some(FeishuScope::PrivateAndGroup {
            chat_id: scope["chat_id"].as_str()?.to_owned(),
        }),
        "private_and_groups" => {
            let ids = scope["chat_ids"].as_array()?;
            FeishuScope::from_groups(
                ids.iter()
                    .map(|id| id.as_str())
                    .collect::<Option<Vec<_>>>()?,
            )
        }
        _ => None,
    }
}

fn scope_entries(saved: &ExternalAccessSettings) -> Vec<ScopeEntry> {
    saved
        .feishu_bindings()
        .into_iter()
        .map(|binding| ScopeEntry {
            profile: binding.profile,
            scope: binding.scope,
        })
        .collect()
}

/// Deserialize `null` and a missing field differently: `Some(None)` when the
/// key is present with a null value, `None` when the key is absent.
fn present_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Same three states for `general_enabled`: absent, `null`, or a bool.
fn present_option_bool<'de, D>(deserializer: D) -> Result<Option<Option<bool>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<bool>::deserialize(deserializer).map(Some)
}

impl Previous {
    fn legacy(&self) -> bool {
        self.feishu_profiles.is_none()
    }

    /// The binding list the client believes is saved.
    fn profiles(&self) -> Vec<String> {
        match &self.feishu_profiles {
            Some(list) => list.clone(),
            None => self.feishu_profile.iter().cloned().collect(),
        }
    }
}

/// The binding list an update asks to save, or `None` when it changes only
/// `general_enabled` and leaves the bindings alone.
enum Requested {
    Unchanged,
    List(Vec<String>),
}

impl Update {
    fn requested(&self) -> Result<Requested, Failure> {
        match (&self.feishu_profiles, &self.feishu_profile) {
            (Some(_), Some(_)) => {
                Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_bindings_invalid"))
            }
            (Some(list), None) => Ok(Requested::List(list.clone())),
            (None, Some(_)) if !self.previous.legacy() => {
                // A client that saw several bindings must send the list, not
                // the legacy single field that would drop the others.
                Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_bindings_invalid"))
            }
            // Legacy shape: the single field is the whole list (null = none).
            (None, Some(Some(single))) => Ok(Requested::List(vec![single.clone()])),
            (None, Some(None)) => Ok(Requested::List(Vec::new())),
            (None, None) => Ok(Requested::Unchanged),
        }
    }
}

type Failure = (StatusCode, &'static str);
const UNAVAILABLE: Failure = (
    StatusCode::SERVICE_UNAVAILABLE,
    "external_access_unavailable",
);
const CONFLICT: Failure = (StatusCode::CONFLICT, "external_access_conflict");
const STALE: Failure = (StatusCode::CONFLICT, "external_access_stale");
const GROUP_INVALID: Failure = (StatusCode::UNPROCESSABLE_ENTITY, "feishu_group_invalid");
const GROUP_LIMIT: Failure = (StatusCode::UNPROCESSABLE_ENTITY, "feishu_group_limit");
const NOT_FOUND: Failure = (StatusCode::NOT_FOUND, "session_not_found");
/// A frozen member (a team awaiting its mapping, an unsupported team, an
/// archived member) keeps its saved bindings but may neither change them
/// nor have them started: the configuration is read-only like the rest of
/// it. The Host's reason for the freeze is carried to the client.
fn frozen_failure(session: &super::WebSession) -> Option<Failure> {
    session
        .input_blocked_reason
        .map(|reason| (StatusCode::CONFLICT, reason))
}

fn error((status, code): Failure) -> Response {
    (status, Json(json!({"error": code}))).into_response()
}

/// One diagnostic line for the external-access routes. The log is the only
/// local evidence a user without the source tree can hand over, so the
/// route, its outcome code and its cost are recorded; identities never are.
/// The fields are an allow-list by construction: there is no parameter for
/// a profile, App ID, open_id, owner label or ticket, so a later edit cannot
/// leak one by passing it here.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ok,
    /// An opted-in save whose client left before the owned task finished;
    /// the save and its activations completed all the same.
    Detached,
    /// A code the route answers with (one of the `Failure` constants of this
    /// module or a `feishu_*` resolution/start code); never free text.
    Code(&'static str),
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Detached => "ok_detached",
            Self::Code(code) => code,
        }
    }
}

fn note(
    state: &AppState,
    route: &'static str,
    session_id: Option<&str>,
    outcome: Outcome,
    started: Instant,
    rows: Option<(usize, usize)>,
) {
    let mut fields = json!({
        "outcome": outcome.label(),
        "elapsed_ms": started.elapsed().as_millis() as u64,
    });
    if let Some(id) = session_id {
        fields["session_id"] = json!(id);
    }
    if let Some((offered, unavailable)) = rows {
        fields["rows"] = json!(offered);
        fields["unavailable"] = json!(unavailable);
    }
    state.runtime_log.record(route, fields);
}

/// The session key a diagnostic line may carry: the request's own id is
/// request text, so it is echoed only when the Host has a session under
/// exactly that key. Anything else (a forged profile, open_id or ticket
/// sent as the path) is recorded as no session at all.
fn known_session<'a>(state: &AppState, id: &'a str) -> Option<&'a str> {
    state
        .sessions
        .lock()
        .map(|sessions| sessions.contains_key(id).then_some(id))
        .unwrap_or(None)
}

fn authorized(state: &AppState, auth: &AuthQuery, headers: &HeaderMap, peer: SocketAddr) -> bool {
    (state.public_access || (peer.ip().is_loopback() && host_is_loopback(headers)))
        && authorized_api_request(state, auth.token.as_deref(), headers, peer)
}

fn projection(
    state: &AppState,
    id: &str,
    expected_epoch: u64,
    profiles: Vec<feishu_process::Profile>,
    discovery_error: Option<&'static str>,
) -> Response {
    let profiles: Vec<_> = profiles
        .into_iter()
        .map(|p| json!({"name":p.name,"app_id":p.app_id,"ready":p.ready,"token_status":p.token_status}))
        .collect();
    let Ok(epoch) = state.mem_epoch.read() else {
        return error(UNAVAILABLE);
    };
    if *epoch != expected_epoch {
        return error(CONFLICT);
    }
    let Ok(sessions) = state.sessions.lock() else {
        return error(UNAVAILABLE);
    };
    let Some(session) = sessions.get(id) else {
        return error(NOT_FOUND);
    };
    let general = general_enabled(&session.external_access, state.agent_api.enabled());
    // Per-binding status comes from the Host's own binding table under this
    // epoch; the gateway child is the only proof of "running". A binding the
    // table knows nothing about (restored, not yet activated) has no error
    // unless the CLI could not even be asked.
    let bindings: Vec<Value> = session
        .external_access
        .feishu_bindings()
        .iter()
        .map(|binding| {
            let running = state
                .external_access
                .running_binding(id, &binding.profile, *epoch);
            let failure = state
                .external_access
                .binding_failure(id, &binding.profile, *epoch)
                .or(if running { None } else { discovery_error });
            json!({
                "profile": binding.profile,
                "app_id": binding.app_id,
                "running": running,
                "scope": scope_projection(binding),
                "error": failure,
            })
        })
        .collect();
    // Legacy single-value fields describe the first binding (the one named by
    // `feishu_profile`) so an older client still shows a truthful status for
    // the binding it knows about; multi-binding clients read `feishu_bindings`.
    let primary = bindings.first().cloned();
    Json(json!({
        "api_path": general.then_some("/api/agent/v1"),
        "agent_id": general.then_some(id),
        "auth_mode": general.then_some(if state.public_access { "webui_token" } else { "loopback" }),
        "scoped": general.then_some(session.external_access.general_enabled == Some(true)),
        "mem_epoch": *epoch,
        "api_available": state.agent_api.enabled(),
        "general_enabled": session.external_access.general_enabled,
        "general_attachments_enabled":session.external_access.general_attachments_enabled,
        "feishu_profile": session.external_access.feishu_profile,
        "feishu_running": primary.as_ref().is_some_and(|b| b["running"] == Value::Bool(true)),
        "feishu_bindings": bindings,
        "feishu_scopes_supported": true,
        "feishu_multi_group_supported": true,
        "feishu_save_and_connect_supported": true,
        "profiles": profiles,
        "feishu_error": primary.as_ref().and_then(|b| b["error"].as_str()),
    }))
    .into_response()
}

// The regular projection never carries credentials. Export only on an
// explicitly requested, authenticated same-origin POST.
pub(super) async fn export_connection(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !headers.contains_key(axum::http::header::ORIGIN)
        || !super::request_origin_allowed(&headers)
        || !authorized(&state, &AuthQuery { token: None }, &headers, peer)
    {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let Ok(sessions) = state.sessions.lock() else {
        return error(UNAVAILABLE);
    };
    let Some(session) = sessions.get(&id) else {
        return error(NOT_FOUND);
    };
    if !state.public_access
        || state.token.is_empty()
        || !general_enabled(&session.external_access, state.agent_api.enabled())
    {
        return error(NOT_FOUND);
    }
    // The stored launch URL includes a query credential; project only its origin.
    let advertised_origin = state.web_instance.lock().ok().and_then(|lease| {
        let raw = lease.info().browser_url.as_deref()?;
        let uri: axum::http::Uri = raw.parse().ok()?;
        let authority = uri.authority()?.as_str();
        let scheme = uri.scheme_str()?;
        (matches!(scheme, "http" | "https") && !authority.contains('@'))
            .then(|| format!("{scheme}://{authority}"))
    });
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(json!({"token": state.token, "advertised_origin": advertised_origin})),
    )
        .into_response()
}

pub(super) async fn get(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
) -> Response {
    let started = Instant::now();
    if !authorized(&state, &auth, &headers, peer) {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let epoch = match state.mem_epoch.read() {
        Ok(value) => *value,
        Err(_) => return error(UNAVAILABLE),
    };
    let Ok(_probe) = state.external_access.discovery.try_lock() else {
        note(
            &state,
            "external_access_get",
            known_session(&state, &id),
            Outcome::Code("external_access_busy"),
            started,
            None,
        );
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let (profiles, failure) = match feishu_process::profiles().await {
        Ok(profiles) => (profiles, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    // The panel reads this on every open, so a success is not logged; the
    // discovery failure is, because the panel shows it as the binding's
    // error and the user has no other way to name it.
    if let Some(failure) = failure {
        note(
            &state,
            "external_access_get",
            known_session(&state, &id),
            Outcome::Code(failure),
            started,
            None,
        );
    }
    projection(&state, &id, epoch, profiles, failure)
}

/// Check whether one Feishu bot App ID can be reached through the local lark-cli
/// without changing any setting. The answer is a stable machine code the Web
/// interface translates; the Host never decides for the user nor starts a gateway.
#[derive(Deserialize)]
pub(super) struct Probe {
    app_id: String,
}

fn probe_error((status, code): Failure) -> Response {
    (
        status,
        Json(json!({ "status": "failed", "reason": code, "hint": "none" })),
    )
        .into_response()
}

pub(super) async fn feishu_probe(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(_id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    Json(probe): Json<Probe>,
) -> Response {
    if !authorized(&state, &auth, &headers, peer) {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let app_id = probe.app_id.trim();
    if app_id.is_empty() || app_id.len() > 64 || !feishu_process::app_id_shape(app_id) {
        return probe_error((StatusCode::UNPROCESSABLE_ENTITY, "feishu_app_id_invalid"));
    }
    let Ok(_probe) = state.external_access.discovery.try_lock() else {
        return probe_error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let profiles = match feishu_process::profiles().await {
        Ok(profiles) => profiles,
        Err(failure) => return probe_error((StatusCode::SERVICE_UNAVAILABLE, failure)),
    };
    let mut matches = profiles.iter().filter(|p| p.app_id == app_id);
    let Some(profile) = matches.next() else {
        // Not configured locally: the CLI is present, this bot simply has no profile yet.
        return (
            StatusCode::OK,
            Json(json!({ "status": "not_found", "reason": "feishu_profile_not_found", "hint": "create_profile" })),
        )
            .into_response();
    };
    if matches.next().is_some() {
        return (
            StatusCode::OK,
            Json(json!({ "status": "ambiguous", "reason": "feishu_profile_ambiguous", "hint": "choose_profile" })),
        )
            .into_response();
    }
    let name = profile.name.clone();
    match feishu_process::resolve(&name).await {
        Ok(identity) => (
            StatusCode::OK,
            Json(json!({
                "status": "ready",
                "reason": "ok",
                "hint": "none",
                "profile": { "name": identity.profile, "app_id": identity.app_id, "ready": true },
            })),
        )
            .into_response(),
        Err("feishu_profile_not_authenticated") => (
            StatusCode::OK,
            Json(json!({ "status": "unauthenticated", "reason": "feishu_profile_not_authenticated", "hint": "login",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        Err("feishu_subscription_unavailable") => (
            StatusCode::OK,
            Json(json!({ "status": "unavailable", "reason": "feishu_subscription_unavailable", "hint": "bot_event_subscription",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        Err("feishu_profile_mismatch") => (
            StatusCode::OK,
            Json(json!({ "status": "unavailable", "reason": "feishu_profile_mismatch", "hint": "recreate_profile",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        // resolve() already told us the CLI is there; any remaining code is a CLI-level failure.
        Err(failure) => probe_error((StatusCode::SERVICE_UNAVAILABLE, failure)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GroupsRequest {
    profile: String,
    page_token: Option<String>,
}

fn group_failure(code: &'static str) -> Failure {
    let code = match code {
        "feishu_profile_not_found" => "feishu_profile_not_authenticated",
        "feishu_profile_not_authenticated"
        | "feishu_profile_mismatch"
        | "feishu_cli_unavailable"
        | "feishu_group_invalid"
        | "feishu_bot_not_in_group" => code,
        _ => "feishu_group_list_unavailable",
    };
    let status = match code {
        "feishu_profile_mismatch" => StatusCode::CONFLICT,
        "feishu_cli_unavailable" | "feishu_group_list_unavailable" => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    (status, code)
}

pub(super) async fn feishu_groups(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    headers: HeaderMap,
    request: Result<Json<GroupsRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !headers.contains_key(axum::http::header::ORIGIN)
        || !authorized(&state, &AuthQuery { token: None }, &headers, peer)
    {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let Json(request) = match request {
        Ok(request) => request,
        Err(axum::extract::rejection::JsonRejection::JsonDataError(_)) => {
            return error(GROUP_INVALID)
        }
        Err(rejection) => return rejection.into_response(),
    };
    if !valid_profile_name(&request.profile)
        || request
            .page_token
            .as_deref()
            .is_some_and(|token| !feishu_process::valid_page_token(token))
    {
        return error(GROUP_INVALID);
    }
    let Ok(_discovery) = state.external_access.discovery.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let snapshot = || -> Result<(u64, Option<String>), Failure> {
        let epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
        if state
            .session_restore_in_progress
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(CONFLICT);
        }
        let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
        let session = sessions.get(&id).ok_or(NOT_FOUND)?;
        if let Some(failure) = frozen_failure(session) {
            return Err(failure);
        }
        Ok((
            *epoch,
            session
                .external_access
                .feishu_binding(&request.profile)
                .and_then(|b| b.app_id),
        ))
    };
    let before = match snapshot() {
        Ok(value) => value,
        Err(failure) => return error(failure),
    };
    let identity = match feishu_process::resolve_group_profile(&request.profile).await {
        Ok(identity) => identity,
        Err(code) => return error(group_failure(code)),
    };
    if before
        .1
        .as_deref()
        .is_some_and(|app| app != identity.app_id)
    {
        return error(group_failure("feishu_profile_mismatch"));
    }
    match feishu_process::group_page(&identity, request.page_token.as_deref()).await {
        Ok(page) => match snapshot() {
            Ok(after) if after == before => {
                ([("cache-control", "no-store")], Json(page)).into_response()
            }
            Ok(_) => error(CONFLICT),
            Err(failure) => error(failure),
        },
        Err(code) => error(group_failure(code)),
    }
}

pub(super) fn general_enabled(settings: &ExternalAccessSettings, inherited: bool) -> bool {
    settings.general_enabled.unwrap_or(inherited)
}

/// What the sidebar shows about an Agent's external input, per channel. The
/// Host is the only authority: `feishu.listening` counts the bindings of
/// this Agent that confirmed their subscription (the consumer printed its
/// ready marker and has not exited); `feishu.total` counts the saved
/// bindings, connected or not, so a stopped binding is never mistaken for
/// none. `general_api` is the effective General API flag (the per-Agent
/// override over the Host default). Counts, never profiles or credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(super) struct ExternalInputProjection {
    pub general_api: bool,
    pub feishu: FeishuListeners,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(super) struct FeishuListeners {
    pub listening: u32,
    pub total: u32,
}

impl ExternalInputProjection {
    /// The effective bit older clients read: any channel that admits a
    /// request right now.
    pub fn accepts(&self) -> bool {
        self.general_api || self.feishu.listening > 0
    }
}

/// Count the bindings of `id` under `epoch` that serve a live connection
/// right now. Call under the table lock. Only the Agent's own bindings
/// under the live epoch count; a stale entry of a previous MEM never does,
/// and a row whose child is down for an in-place restore does not either
/// (its row stays, so the App ID stays taken, but nothing is listening).
fn listening_bindings(table: &RuntimeState, id: &str, epoch: u64) -> usize {
    table
        .bindings
        .iter()
        .filter(|(key, binding)| key.session == id && binding.epoch == epoch && binding.running())
        .count()
}

/// The projection of `session` from the binding table and the General API
/// flag. The caller holds the sessions lock and the table lock, and passes
/// the live MEM epoch it holds (lock order MEM → sessions → table: this
/// never takes the MEM lock itself). No profile or credential leaves here.
///
/// Three layers stay apart: what the user saved (`external_access`, never
/// touched here), what is effectively open right now (this projection), and
/// what the command path admits. A frozen Agent (archived, or a team whose
/// migration is not confirmed) admits nothing through any channel, so no
/// channel is shown as open for it, whatever it saved; `feishu.total` still
/// counts the saved bindings, so a frozen member keeps its configuration.
fn external_input_projection(
    state: &AppState,
    session: &super::WebSession,
    table: &RuntimeState,
    epoch: u64,
) -> ExternalInputProjection {
    let frozen = session.input_blocked_reason.is_some();
    ExternalInputProjection {
        general_api: !frozen
            && general_enabled(&session.external_access, state.agent_api.enabled()),
        feishu: FeishuListeners {
            listening: u32::try_from(listening_bindings(table, &session.session_id, epoch))
                .unwrap_or(u32::MAX),
            total: u32::try_from(session.external_access.feishu_bindings().len())
                .unwrap_or(u32::MAX),
        },
    }
}

// Publish only the effective bits, never profiles or process credentials.
// Call under the sessions lock and the table lock, with the live epoch the
// caller holds, so edits and gateway exits are ordered with snapshots and
// the count is the one that is being written. The event carries both
// channels so a client can tell a Feishu listener from a General API route;
// the single bit stays for older clients.
fn project_input(
    state: &AppState,
    session: &mut super::WebSession,
    table: &RuntimeState,
    epoch: u64,
) {
    let next = external_input_projection(state, session, table, epoch);
    let enabled = next.accepts();
    if session.external_input != next {
        session.external_input = next;
        session.accepts_external_input = enabled;
        super::publish_semantic(
            state,
            super::WireEvent::SessionExternalInputChanged {
                session_id: session.session_id.clone(),
                accepts_external_input: enabled,
                external_input: next,
            },
        );
    }
}

/// Compare the saved bindings with what the client saw. Returns the saved
/// App ID of the first binding when the client's picture matches, so the
/// caller can pass it to `activate`.
/// The General API flag a PUT asks for: `None` keeps the saved one, `Some(x)`
/// writes `x` (and `Some(None)` means inherit the Host default).
fn requested_general_flag(
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> Option<bool> {
    general_enabled.unwrap_or(saved.general_enabled)
}

/// Settings for a PUT that leaves the binding list alone: only the General
/// API flag may change, and it must change even though nothing else does.
fn unchanged_settings(
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: requested_general_flag(saved, general_enabled),
        ..saved.clone()
    }
}

/// Settings for a PUT that names the whole list with resolved App IDs.
fn list_settings(
    resolved: Vec<(String, String)>,
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> Result<ExternalAccessSettings, Failure> {
    let bindings =
        resolved
            .into_iter()
            .map(|(profile, app_id)| match saved.feishu_binding(&profile) {
                Some(old) if old.app_id.as_deref() == Some(&app_id) => old,
                _ => FeishuBinding::private(profile, Some(app_id)),
            });
    scoped_settings(bindings, saved, general_enabled)
}

fn scoped_settings(
    bindings: impl IntoIterator<Item = FeishuBinding>,
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> Result<ExternalAccessSettings, Failure> {
    match ExternalAccessSettings::from_feishu_bindings(bindings) {
        Ok(bindings) => Ok(ExternalAccessSettings {
            general_enabled: requested_general_flag(saved, general_enabled),
            feishu_reconnect: ExternalAccessSettings::retain_reconnect(saved, &bindings),
            ..bindings
        }),
        Err("feishu_bindings_limit") => {
            Err((StatusCode::PAYLOAD_TOO_LARGE, "feishu_bindings_limit"))
        }
        Err("feishu_group_invalid") => Err(GROUP_INVALID),
        Err(_) => Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_invalid")),
    }
}

/// The edits of one save that add group IDs to a binding: at most this many
/// bindings per PUT read the CLI's joined list, so one save's verification
/// time stays bounded whatever the number of groups.
const MAX_GROUP_VERIFICATIONS_PER_SAVE: usize = 4;

/// Whether `edit` asks for the same audience as `saved`: the canonical
/// scope sets are equal, whatever order the IDs arrived in.
fn same_audience(saved: &FeishuScope, edit: &FeishuScope) -> bool {
    saved == edit
}

/// The discovery slot (shared with the group listing) is taken here, after
/// the edits are validated and only when at least one of them adds IDs and
/// will read the CLI, and is held for the whole proof — a narrowing, a
/// clear or a reorder takes it never, and a listing can never run beside
/// an addition proof.
async fn apply_scope_edits(
    state: &AppState,
    saved: &ExternalAccessSettings,
    next: ExternalAccessSettings,
    edits: &[ScopeEdit],
    general_enabled: Option<Option<bool>>,
) -> Result<ExternalAccessSettings, Failure> {
    let mut bindings = next.feishu_bindings();
    let mut edited = HashSet::new();
    let mut verifications = 0;
    for edit in edits {
        // Over the per-binding bound is its own answer, checked before the
        // malformed-scope verdict so the client can tell them apart.
        if edit.scope.over_group_limit() {
            return Err(GROUP_LIMIT);
        }
        if !edit.scope.valid()
            || !edited.insert(&edit.profile)
            || !bindings.iter().any(|b| b.profile == edit.profile)
        {
            return Err(GROUP_INVALID);
        }
        let current = bindings
            .iter()
            .find(|b| b.profile == edit.profile)
            .map(|b| &b.scope)
            .ok_or(GROUP_INVALID)?;
        // Adding any ID is a broadening the user must confirm per binding;
        // narrowing, reordering and clearing need no confirmation, and
        // remain possible even when the CLI cannot be reached.
        let adds = edit
            .scope
            .groups()
            .iter()
            .any(|id| !current.contains_group(id));
        if adds && !edit.confirm_group {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "feishu_group_confirm_required",
            ));
        }
        if adds {
            verifications += 1;
        }
    }
    if verifications > MAX_GROUP_VERIFICATIONS_PER_SAVE {
        return Err(GROUP_INVALID);
    }
    let _discovery = if verifications > 0 {
        Some(
            state
                .external_access
                .discovery
                .try_lock()
                .map_err(|_| (StatusCode::TOO_MANY_REQUESTS, "external_access_busy"))?,
        )
    } else {
        None
    };
    for edit in edits {
        let binding = bindings
            .iter_mut()
            .find(|b| b.profile == edit.profile)
            .ok_or(GROUP_INVALID)?;
        if same_audience(&binding.scope, &edit.scope) {
            continue;
        }
        // Only a broadening is proven against the CLI: IDs the user merely
        // keeps were proven when they were saved, and every saved ID is
        // proven again at each (re)start. A narrowing or clear needs no CLI.
        let current = binding.scope.clone();
        let keeps_every_group = edit
            .scope
            .groups()
            .iter()
            .all(|id| current.contains_group(id));
        if keeps_every_group {
            binding.set_scope(edit.scope.clone());
            continue;
        }
        let identity = feishu_process::resolve_group_profile(&binding.profile)
            .await
            .map_err(group_failure)?;
        if binding.app_id.as_deref() != Some(&identity.app_id) {
            return Err(group_failure("feishu_profile_mismatch"));
        }
        let proof = match feishu_process::verify_groups(&identity, edit.scope.groups()).await {
            Ok(proof) => proof,
            Err(failure) => {
                return match failure {
                    feishu_process::GroupProofFailure::NotIn(_) => {
                        Err(group_failure("feishu_bot_not_in_group"))
                    }
                    feishu_process::GroupProofFailure::Unavailable => {
                        Err(group_failure("feishu_group_list_unavailable"))
                    }
                }
            }
        };
        binding.set_scope(edit.scope.clone());
        binding.set_group_names(proof.names);
    }
    scoped_settings(bindings, saved, general_enabled)
}

fn apply_general_files(
    update: &Update,
    saved: &ExternalAccessSettings,
    next: &mut ExternalAccessSettings,
) -> Result<(), Failure> {
    if update.general_attachments_enabled.is_some()
        && update.previous.general_attachments_enabled != Some(saved.general_attachments_enabled)
    {
        return Err(CONFLICT);
    }
    if update.general_attachments_enabled == Some(true) && next.general_enabled != Some(true) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "attachment_access_invalid",
        ));
    }
    next.general_attachments_enabled = next.general_enabled == Some(true)
        && update
            .general_attachments_enabled
            .unwrap_or(saved.general_enabled == Some(true) && saved.general_attachments_enabled);
    Ok(())
}

fn saved_matches(session: &super::WebSession, previous: &Previous) -> Result<(), Failure> {
    let saved = &session.external_access;
    if previous
        .feishu_scopes
        .as_ref()
        .is_some_and(|scopes| *scopes != scope_entries(saved))
    {
        return Err(STALE);
    }
    if saved.general_enabled != previous.general_enabled
        || previous
            .general_attachments_enabled
            .is_some_and(|seen| seen != saved.general_attachments_enabled)
    {
        return Err(CONFLICT);
    }
    // A legacy client saw one binding; it may still save when exactly that
    // one is saved and nothing else. More than one saved binding means a
    // legacy client's picture is incomplete: it must not overwrite them.
    if previous.legacy() {
        return if previous.feishu_profile == saved.feishu_profile
            && saved.feishu_bindings.is_empty()
        {
            Ok(())
        } else {
            Err(CONFLICT)
        };
    }
    let seen = previous.profiles();
    let actual: Vec<String> = saved
        .feishu_bindings()
        .into_iter()
        .map(|b| b.profile)
        .collect();
    if seen == actual {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

/// Bindings whose gateway must be revoked: every profile the update removed,
/// and every kept profile whose App ID changed (a different bot behind the
/// same local profile name). A kept binding whose App ID is unchanged keeps
/// its running gateway and its token.
fn revoked_profiles(saved: &ExternalAccessSettings, next: &ExternalAccessSettings) -> Vec<String> {
    saved
        .feishu_bindings()
        .into_iter()
        .filter(|old| {
            !next
                .feishu_binding(&old.profile)
                .is_some_and(|new| old.same_authority(&new))
        })
        .map(|old| old.profile)
        .collect()
}

/// Persist `next` under the Web command lock order. Every binding the update
/// removes or re-identifies is revoked; the others keep running. Returns the
/// revoked gateways so the caller can stop them outside the lock.
fn persist(
    state: &AppState,
    id: &str,
    epoch: u64,
    previous: &Previous,
    next: &ExternalAccessSettings,
) -> Result<Vec<Binding>, Failure> {
    // Same lock order as Web commands; write barrier serializes with Agent API admission.
    let _barrier = state
        .command_global_barrier
        .write()
        .map_err(|_| UNAVAILABLE)?;
    let live_epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    if *live_epoch != epoch
        || state
            .session_restore_in_progress
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err(CONFLICT);
    }
    // The barrier alone does not make this directory ours: a reset whose
    // rollback was refused closes MEM writes and releases this Host's lease
    // without bumping the epoch, so the same-epoch check above passes. Verify
    // ownership (and admission) after the barrier and before any write.
    if let Err(error) = super::mem_admission_refusal(state) {
        return Err(if error == "mem_switch_in_progress" {
            CONFLICT
        } else {
            UNAVAILABLE
        });
    }
    let store = current_session_store(state).map_err(|_| UNAVAILABLE)?;
    let mut sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let session = sessions.get_mut(id).ok_or(NOT_FOUND)?;
    // Judged under the Session lock from the Host's own projection, so no
    // second lock order is introduced.
    if let Some(failure) = frozen_failure(session) {
        return Err(failure);
    }
    saved_matches(session, previous)?;
    let mut table = state.external_access.locked().ok_or(UNAVAILABLE)?;
    let saved_before = session.external_access.clone();
    if &session.external_access != next {
        let mut stored = stored_session_from_web_session_with_store(&store, session);
        stored.external_access.clone_from(next);
        store.upsert_session(&stored).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "external_access_save_failed",
            )
        })?;
        // Scoped requests of a revoked binding lose their permit with the
        // binding itself; the general API and every other binding are
        // untouched unless they are the ones being changed.
        if session.external_access.general_attachments_enabled != next.general_attachments_enabled
            || session.external_access.general_enabled != next.general_enabled
        {
            session.file_generation = Default::default();
        }
        state.agent_api.revoke_removed(id, next);
        session.external_access.clone_from(next);
        if let Ok(manager) = state.manager.lock() {
            for worker in &session.workers {
                if let Some(handle) = manager.handle(&worker.worker_id) {
                    if let Err(error) = handle
                        .update_external_reply_guidance(guidance(next, state.agent_api.enabled()))
                    {
                        state
                            .runtime_log
                            .record("external_guidance_update_failed", json!({"reason": error}));
                    }
                }
            }
        } else {
            state.runtime_log.record(
                "external_guidance_update_failed",
                json!({"reason": "worker_manager_poisoned"}),
            );
        }
    }
    // Compare against the saved settings captured before the clone above.
    let revoked: Vec<Binding> = revoked_profiles(&saved_before, next)
        .into_iter()
        .filter_map(|profile| {
            let key = Key::new(id, &profile);
            table.failures.remove(&key);
            if let Some(plan) = &mut table.recovery {
                plan.pending.remove(&key);
            }
            if let Some(plan) = &mut table.reconnect {
                plan.pending.remove(&key);
            }
            table.bindings.remove(&key)
        })
        .collect();
    // Only this Agent's own children count; another Agent's listener never
    // makes this one accept external input.
    project_input(state, session, &table, epoch);
    Ok(revoked)
}

/// A fresh opaque ticket for one recovery claim. This is a claim ticket,
/// not a credential of any connection: a connection admits nothing by
/// ticket, only by its live binding.
fn token(prefix: &str) -> Result<String, &'static str> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "feishu_token_unavailable")?;
    let mut token = prefix.to_string();
    for byte in bytes {
        write!(token, "{byte:02x}").expect("write to String");
    }
    Ok(token)
}

fn result_scope(app_id: &str, user_open_id: &str) -> String {
    use ring::digest::{digest, SHA256};
    digest(&SHA256, format!("{}:{}", app_id, user_open_id).as_bytes())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `running` counts every other managed gateway. The limit applies to
/// concurrent child processes, not to saved bindings.
fn gateway_capacity_exhausted(running: usize) -> bool {
    running >= MAX_GATEWAYS
}

/// Why `binding` (under `other`) blocks a new gateway for `key` with the same
/// App ID: `None` when it does not. The same key replaces itself; an entry
/// whose child exited (or that only records a start failure) holds nothing,
/// so the same App ID may be bound elsewhere or re-saved here; a binding with
/// the same App ID under another profile of the same Agent is a duplicate
/// identity, and under another Agent the App ID is in use.
fn identity_conflict(
    other: &Key,
    binding: &Binding,
    key: &Key,
    app_id: &str,
) -> Option<&'static str> {
    if other == key || !binding.listening() || binding.app_id != app_id {
        return None;
    }
    Some(if other.session == key.session {
        "feishu_duplicate_binding"
    } else {
        "feishu_app_in_use"
    })
}

/// Decide whether a gateway for `key` with App ID `app_id` may start now.
/// Another binding of the same Agent with the same App ID is a duplicate
/// identity; a binding of another Agent with the same App ID is in use; a
/// full Host is out of capacity. A stopped binding under the same key is
/// reusable and does not count.
/// `skip` is the one row an in-place restore is about to fill again: it
/// holds the very place (App ID, capacity) the restore needs, so it is
/// left out of both the identity check and the capacity count. A first
/// start passes `None`.
fn admission_failure(
    bindings: &HashMap<Key, Binding>,
    key: &Key,
    app_id: &str,
) -> Option<&'static str> {
    admission_around(bindings, key, None, app_id)
}

fn admission_failure_excluding(
    bindings: &HashMap<Key, Binding>,
    key: &Key,
    app_id: &str,
) -> Option<&'static str> {
    admission_around(bindings, key, Some(key), app_id)
}

fn admission_around(
    bindings: &HashMap<Key, Binding>,
    key: &Key,
    skip: Option<&Key>,
    app_id: &str,
) -> Option<&'static str> {
    for (other, binding) in bindings {
        if skip.is_some_and(|skipped| skipped == other) {
            continue;
        }
        if let Some(reason) = identity_conflict(other, binding, key, app_id) {
            return Some(reason);
        }
    }
    gateway_capacity_exhausted(
        bindings
            .iter()
            .filter(|(other, binding)| {
                !skip.is_some_and(|skipped| skipped == *other) && binding.listening()
            })
            .count(),
    )
    .then_some("feishu_gateway_limit")
}

/// Start (or restart) one binding's gateway and adopt it. Everything that
/// can change while the CLI answers is checked again afterwards: epoch, the
/// saved settings still naming this profile with this App ID, Host capacity
/// and App ID uniqueness. A child that fails adoption is dropped, which
/// kills its process group.
/// Start one connection the user approved. `approved_owner` is the owner
/// scope the user saw in the claim (none when the profile could not be
/// resolved then); the identity resolved now must match it, so a sign-in
/// change between the list and the confirm is refused, never adopted.
///
/// Every fact that can change while this awaits (MEM epoch, the Agent's row,
/// its deletion gate, the saved binding, admission) is read again under the
/// same locks right before the child is spawned and right before it is
/// adopted, so a start that was overtaken by a delete, a MEM switch or a
/// re-save lands nothing.
#[allow(clippy::too_many_arguments)]
async fn activate(
    state: &AppState,
    id: &str,
    epoch: u64,
    profile: &str,
    app_id: &str,
    approved_owner: Option<&str>,
    audience: &FeishuScope,
) -> Result<(), &'static str> {
    let key = Key::new(id, profile);
    // Lock order everywhere: MEM → sessions → table. One table lock, so
    // no path waits on another.
    {
        let live_epoch = state
            .mem_epoch
            .read()
            .map_err(|_| "external_access_unavailable")?;
        if *live_epoch != epoch {
            return Err("external_access_conflict");
        }
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        let Some(session) = sessions.get(id) else {
            return Err("external_access_conflict");
        };
        let mut table = state
            .external_access
            .locked()
            .ok_or("external_access_unavailable")?;
        // A frozen member's bindings start only once the member may work;
        // the configuration itself stays saved.
        if let Some((_, reason)) = frozen_failure(session) {
            return Err(reason);
        }
        if table.deleting.contains(id) || !saved_binding_matches(session, profile, app_id, audience)
        {
            return Err("external_access_conflict");
        }
        if table
            .bindings
            .get(&key)
            .is_some_and(|b| b.epoch == epoch && b.listening())
        {
            return Ok(());
        }
        // A stale binding under this key (old epoch, stopped child) is replaced.
        table.bindings.remove(&key);
        if let Some(reason) = admission_failure(&table.bindings, &key, app_id) {
            return Err(reason);
        }
    }
    let identity = feishu_process::resolve(profile).await?;
    let scope = result_scope(&identity.app_id, &identity.user_open_id);
    if identity.app_id != app_id || approved_owner.is_some_and(|owner| owner != scope) {
        return Err("feishu_profile_mismatch");
    }
    // Tests may hold a start here to interleave a delete or an error.
    #[cfg(test)]
    if let Some(mut release) = state
        .external_access
        .test_hooks
        .lock()
        .ok()
        .and_then(|mut hooks| hooks.before_spawn.take())
    {
        release.recv().await;
    }
    // The child is spawned under the locks, after `start`'s own awaits and
    // with the command already built: the delete gate is held from the
    // last check through the process creation, so a delete that closed the
    // gate before it spawns nothing, and one that closes it after finds the
    // row and removes it. Locks: MEM → sessions → table, held for the
    // check and the synchronous spawn only (no await).
    let spawn_guarded = |command: &mut tokio::process::Command| {
        let live_epoch = state
            .mem_epoch
            .read()
            .map_err(|_| "external_access_unavailable")?;
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        let table = state
            .external_access
            .locked()
            .ok_or("external_access_unavailable")?;
        if *live_epoch != epoch || table.deleting.contains(id) {
            return Err("external_access_conflict");
        }
        let Some(session) = sessions.get(id) else {
            return Err("external_access_conflict");
        };
        // A frozen Agent (archived, or a team awaiting confirmation) gets no
        // new listener: its rows already refuse every input, and a child
        // started here would only be killed at its adoption. Read under the
        // lock the spawn already holds.
        if frozen_failure(session).is_some() {
            return Err("external_access_conflict");
        }
        if !saved_binding_matches(session, profile, app_id, audience) {
            return Err("external_access_conflict");
        }
        if let Some(reason) = admission_failure(&table.bindings, &key, app_id) {
            return Err(reason);
        }
        command.spawn().map_err(|_| "feishu_gateway_unavailable")
    };
    let binding = {
        let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE.1)?;
        sessions
            .get(id)
            .and_then(|s| s.external_access.feishu_binding(profile))
            .filter(|b| b.scope == *audience && b.app_id.as_deref() == Some(app_id))
            .ok_or(CONFLICT.1)?
    };
    let link =
        feishu_link::start(state, &identity, id, binding, &scope, epoch, spawn_guarded).await?;
    let state = state.clone();
    let app_id = app_id.to_owned();
    tokio::task::spawn_blocking(move || {
        adopt(
            &state,
            &key,
            &key.session,
            epoch,
            &key.profile,
            &app_id,
            &identity.app_id,
            link,
        )
    })
    .await
    .map_err(|_| "feishu_gateway_unavailable")?
}

/// Adopt a started connection: the gate is held from the read through the
/// insert and the projection, so a delete that closes the gate either lands
/// before this (and the child is killed here) or after it (and removes the
/// row). A connection whose child already ended is not adopted at all: its
/// link is dropped outside every lock (which aborts its task and kills its
/// process group) and the start is reported as an exit.
#[allow(clippy::too_many_arguments)]
fn adopt(
    state: &AppState,
    key: &Key,
    id: &str,
    epoch: u64,
    profile: &str,
    app_id: &str,
    identity_app_id: &str,
    link: feishu_link::Link,
) -> Result<(), &'static str> {
    // The reconnect intent is persisted here (see below), so the store is
    // opened first: the MEM lock comes before the Session lock everywhere.
    // A store that cannot be opened still lets the connection be adopted;
    // only the automatic prompt is lost, and that is logged.
    let store = current_session_store(state);
    let live_epoch = state
        .mem_epoch
        .read()
        .map_err(|_| "external_access_unavailable")?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let mut table = state
        .external_access
        .locked()
        .ok_or("external_access_unavailable")?;
    // The frozen check closes the window between a manifest edit that marks
    // the row (phase 2 of its commit) and the archive's own gate: a child
    // whose ready marker lands in between is refused here, not adopted.
    let refused = if *live_epoch != epoch
        || table.deleting.contains(id)
        || !sessions
            .get(id)
            .is_some_and(|session| saved_binding_matches(session, profile, app_id, link.audience()))
        || sessions
            .get(id)
            .is_some_and(|session| frozen_failure(session).is_some())
    {
        Some("external_access_conflict")
    } else {
        admission_failure(&table.bindings, key, app_id)
    };
    let Some(session) = sessions.get_mut(id) else {
        drop((table, sessions, live_epoch));
        drop(link);
        return Err("external_access_conflict");
    };
    if let Some(reason) = refused {
        drop((table, sessions, live_epoch));
        drop(link);
        return Err(reason);
    }
    // A consumer that ended between its ready marker and this adoption is
    // never adopted: no row, no projection, no reconnect intent. Its link
    // is dropped outside the locks (which kills the process group) and the
    // start is reported as an exit, so the caller records the failure and
    // answers `feishu_running: false`, in step with the projection. Two
    // verdicts, read under the table lock: the child's exit, and the
    // task's own end-of-stream peek (the stream may end while the process
    // is still alive).
    if !link.is_running() {
        drop((table, sessions, live_epoch));
        drop(link);
        return Err("feishu_gateway_exited");
    }
    // The registration gate is claimed before the row is inserted, under
    // the table lock: the task reads its first business event only once
    // its binding exists, and an event the child delivered right after its
    // ready marker waited instead of being refused as "not a binding" and
    // dropped. The claim arbitrates with the task's own end-of-stream peek
    // on one atomic: if the stream ended meanwhile the claim sees the ENDED
    // marker and refuses here, with the link still in hand. Nothing is
    // published and no row remains; the task is woken only after the row is
    // in the table (`release`), so no path — reply or reaction, which do
    // not wait for this lock — serves before the binding exists.
    if let Err(reason) = link.claim() {
        drop((table, sessions, live_epoch));
        drop(link);
        return Err(reason);
    }
    table.bindings.insert(
        key.clone(),
        Binding {
            app_id: identity_app_id.to_owned(),
            epoch,
            link: Some(link),
        },
    );
    // Wake the task now that its row exists (still under the table lock,
    // before the projection: the first event may be served right away and
    // finds the binding, not a refusal). The row just inserted carries the
    // link by construction.
    table
        .bindings
        .get_mut(key)
        .and_then(|binding| binding.link.as_mut())
        .expect("the binding just inserted carries its link")
        .release();
    table.failures.remove(key);
    project_input(state, session, &table, epoch);
    drop(table);
    // The connection is up: from now on an unexpected exit is a disconnect
    // the user may be asked to reconnect. The intent is persisted before it
    // is kept in memory, so the two never disagree; a failed write keeps the
    // connection (the user approved it) and only loses the automatic prompt.
    if !session.external_access.reconnect_requested(profile) {
        let mut next = session.external_access.clone();
        next.feishu_reconnect.push(profile.to_owned());
        // A lost MEM lease closes writes: keep the connection (the user
        // approved it) but never persist the intent into a directory this
        // Host no longer owns.
        let persisted = if super::mem_ownership_refusal(state).is_ok() {
            store.and_then(|store| {
                let mut stored = stored_session_from_web_session_with_store(&store, session);
                stored.external_access.clone_from(&next);
                store.upsert_session(&stored)
            })
        } else {
            Err("mem_workspace_unavailable".to_string())
        };
        match persisted {
            Ok(()) => session.external_access = next,
            Err(error) => state.runtime_log.record(
                "external_reconnect_intent_persistence_failed",
                json!({ "reason": error }),
            ),
        }
    }
    drop((sessions, live_epoch));
    Ok(())
}

/// Whether the Agent still saves `profile` with exactly this App ID.
fn saved_binding_matches(
    session: &super::WebSession,
    profile: &str,
    app_id: &str,
    audience: &FeishuScope,
) -> bool {
    session
        .external_access
        .feishu_binding(profile)
        .is_some_and(|b| {
            b.app_id.as_deref() == Some(app_id) && &b.scope == audience && b.scope.valid()
        })
}

/// Validate every requested profile name and resolve each to the local
/// profile it names (by name, or by `cli_…` App ID when exactly one local
/// profile has it). Returns the resolved `(profile, app_id)` pairs in request
/// order, or the machine code that stopped it.
async fn resolve_requested(
    requested: &[String],
    previous: &Previous,
    saved_app_ids: &HashMap<String, String>,
) -> Result<Vec<(String, String)>, Failure> {
    for name in requested {
        if name.is_empty()
            || name.len() > 128
            || name.trim() != name
            || name.chars().any(char::is_control)
        {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_invalid"));
        }
    }
    // A kept binding keeps the App ID the Host verified for it: the client
    // saw it in `previous` and the saved settings still carry it. Discovery is
    // not consulted for it, so removing another binding works while the CLI is
    // down, and a local profile that was re-bound to a different application
    // does not silently change identity here; re-binding needs an explicit
    // re-add (uncheck, then check and save) or a probe.
    let seen = previous.profiles();
    let needs_discovery = requested
        .iter()
        .any(|name| !(seen.contains(name) && saved_app_ids.contains_key(name)));
    let (profiles, discovery_error) = if needs_discovery {
        match feishu_process::profiles().await {
            Ok(profiles) => (profiles, None),
            Err(failure) => (Vec::new(), Some(failure)),
        }
    } else {
        (Vec::new(), None)
    };
    let mut resolved = Vec::with_capacity(requested.len());
    for name in requested {
        if seen.contains(name) {
            if let Some(app_id) = saved_app_ids.get(name) {
                resolved.push((name.clone(), app_id.clone()));
                continue;
            }
            // The client kept it, but the Host has no verified App ID for it
            // (a saved row without one). Keeping a binding is not consent to
            // a newly discovered bot: it must be re-added explicitly.
            return Err((StatusCode::CONFLICT, "feishu_profile_unverified"));
        }
        if let Some(failure) = discovery_error {
            return Err((StatusCode::SERVICE_UNAVAILABLE, failure));
        }
        let mut matches = profiles.iter().filter(|p| p.name == *name);
        let mut by_app = profiles.iter().filter(|p| p.app_id == *name);
        let first = if let Some(matched) = matches.next() {
            if matches.next().is_some() {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_ambiguous"));
            }
            Some(matched)
        } else {
            let first = by_app.next();
            if first.is_some() && by_app.next().is_some() {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_ambiguous"));
            }
            first
        };
        let Some(profile) = first else {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_not_found"));
        };
        // A saved profile that now resolves to another application changed
        // identity under its name: refuse rather than accept the new bot.
        if let Some(saved) = saved_app_ids.get(&profile.name) {
            if saved != &profile.app_id {
                return Err((StatusCode::CONFLICT, "feishu_profile_mismatch"));
            }
        }
        resolved.push((profile.name.clone(), profile.app_id.clone()));
    }
    Ok(resolved)
}

/// The settings PUT. Every refusal is one diagnostic line in the bounded
/// runtime log with its exact outcome code — never the body, a profile, an
/// App ID or a chat ID — because the user has only that log to hand over.
pub(super) async fn put(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    request: Result<Json<Update>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let started = Instant::now();
    match put_inner(state.clone(), peer, id.clone(), auth, headers, request).await {
        Ok(put) => put.response,
        Err(Refused {
            failure: (status, code),
            logged,
        }) => {
            // A refusal of an owned (opted-in) save is logged by the task
            // that produced it, so the code is never written twice.
            if !logged {
                note(
                    &state,
                    "external_access_put",
                    known_session(&state, &id),
                    Outcome::Code(code),
                    started,
                    None,
                );
            }
            error((status, code))
        }
    }
}

/// A finished PUT. (An owned task's success line is written by the task.)
struct Finished {
    response: Response,
}

/// A refused PUT, with whether its line was already written.
struct Refused {
    failure: Failure,
    logged: bool,
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            logged: false,
        }
    }
}

async fn put_inner(
    state: AppState,
    peer: SocketAddr,
    id: String,
    auth: AuthQuery,
    headers: HeaderMap,
    request: Result<Json<Update>, axum::extract::rejection::JsonRejection>,
) -> Result<Finished, Refused> {
    if !authorized(&state, &auth, &headers, peer) {
        return Err((StatusCode::UNAUTHORIZED, "unauthorized").into());
    }
    let Json(update) = match request {
        Ok(update) => update,
        Err(axum::extract::rejection::JsonRejection::JsonDataError(ref data))
            if data
                .body_text()
                .split_once(": feishu_scopes")
                .is_some_and(|(_, path)| path.starts_with(['[', '.', ':']))
                || data.body_text().contains(": previous.feishu_scopes") =>
        {
            return Err(GROUP_INVALID.into());
        }
        // The framework's own rejection (malformed JSON, a wrong type
        // outside the scope fields) keeps its response as before.
        Err(rejection) => {
            return Ok(Finished {
                response: rejection.into_response(),
            })
        }
    };
    if update.feishu_scopes.is_some() && update.previous.feishu_scopes.is_none() {
        return Err(STALE.into());
    }
    let requested = match update.requested() {
        Ok(requested) => requested,
        Err(failure) => return Err(failure.into()),
    };
    // The permit is taken on a shared handle, so the guard is `'static`
    // and can travel into the owned task below.
    let update_gate = Arc::clone(&state.external_access.update);
    let Ok(permit) = update_gate.try_lock_owned() else {
        return Err((StatusCode::TOO_MANY_REQUESTS, "external_access_busy").into());
    };
    if !update.save_and_connect {
        return apply_update(state, &id, update, requested, permit)
            .await
            .map(|response| Finished { response })
            .map_err(|failure| Refused {
                failure,
                logged: false,
            });
    }
    if let Err(failure) = save_and_connect_names_bindings(&update, &requested) {
        return Err(Refused {
            failure,
            logged: false,
        });
    }
    // An opted-in save owns its listener starts, which can take as long as
    // the start timeout allows. A cancelled HTTP handler drops every future
    // it awaits, so the lock guard alone would not keep the work alive: the
    // accepted save runs as a Host-owned task that holds the permit from
    // the persist through the last activation. The handler only relays its
    // result; when the client is gone the task still finishes, writes its
    // own diagnostic line, and the projection (not the lost response) is
    // the truth.
    let started = Instant::now();
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Finished, Refused>>();
    let task_state = state.clone();
    let task_id = id.clone();
    tokio::spawn(async move {
        let outcome = apply_update(task_state.clone(), &task_id, update, requested, permit).await;
        let result = outcome
            .map(|response| Finished { response })
            .map_err(|failure| Refused {
                failure,
                logged: true,
            });
        // The diagnostic line is written by the task itself, so a save whose
        // client left before it finished is still recorded, with its own
        // outcome label.
        let outcome = match &result {
            Ok(_) if tx.is_closed() => Outcome::Detached,
            Ok(_) => Outcome::Ok,
            Err(refused) => Outcome::Code(refused.failure.1),
        };
        note(
            &task_state,
            "external_access_put",
            known_session(&task_state, &task_id),
            outcome,
            started,
            None,
        );
        let _ = tx.send(result);
    });
    // Dropping this future (a cancelled handler) drops the receiver, not the
    // task: the save keeps running to the end of its activations.
    match rx.await {
        Ok(result) => result,
        // The task ended without a result: it panicked, which is a Host
        // defect reported as unavailable and left to the panic hook.
        Err(_) => Err(Refused {
            failure: UNAVAILABLE,
            logged: false,
        }),
    }
}

/// Everything after the update permit: the stale/frozen checks, the CLI
/// resolution and proof, the persist, the revoked listeners and — for an
/// opted-in save — the activations of the start targets.
async fn apply_update(
    state: AppState,
    id: &str,
    update: Update,
    requested: Requested,
    _permit: tokio::sync::OwnedMutexGuard<()>,
) -> Result<Response, Failure> {
    let epoch = update.mem_epoch;
    // Refuse a stale/frozen group change before consulting the external CLI.
    if update.feishu_scopes.is_some() {
        match state.mem_epoch.read() {
            Ok(live)
                if *live == epoch
                    && !state
                        .session_restore_in_progress
                        .load(std::sync::atomic::Ordering::SeqCst) => {}
            Ok(_) => return Err(STALE),
            Err(_) => return Err(UNAVAILABLE),
        }
    }
    let saved = match state.sessions.lock() {
        Ok(sessions) => match sessions.get(id) {
            Some(session) => {
                if update.feishu_scopes.is_some() {
                    if let Some(failure) = frozen_failure(session) {
                        return Err(failure);
                    }
                    if let Err(failure) = saved_matches(session, &update.previous) {
                        return Err(if failure == CONFLICT { STALE } else { failure });
                    }
                }
                session.external_access.clone()
            }
            None => return Err(NOT_FOUND),
        },
        Err(_) => return Err(UNAVAILABLE),
    };
    let saved_app_ids: HashMap<String, String> = saved
        .feishu_bindings()
        .into_iter()
        .filter_map(|b| b.app_id.map(|app_id| (b.profile, app_id)))
        .collect();
    let mut next = match requested {
        // The Feishu list is untouched, but the General API flag in the same
        // PUT is still a change and must take effect.
        Requested::Unchanged => unchanged_settings(&saved, update.general_enabled),
        Requested::List(list) => {
            let resolved = match resolve_requested(&list, &update.previous, &saved_app_ids).await {
                Ok(resolved) => resolved,
                Err(failure) => return Err(failure),
            };
            match list_settings(resolved, &saved, update.general_enabled) {
                Ok(next) => next,
                Err(failure) => return Err(failure),
            }
        }
    };
    // An opted-in save decides everything that decides whether it may start
    // anything BEFORE the group proof reads the CLI: which bindings it will
    // start (a profile the list adds, or a retained one whose requested
    // scope differs from the saved audience), whether that is within the
    // per-save bound, and whether each one is the identity the user saw.
    // Derived from the requested edits, so the proof below only ever runs
    // for a save that is otherwise accepted.
    let targets = if update.save_and_connect {
        let targets = requested_start_targets(&update, &saved, &next)?;
        check_connect_limit(&targets)?;
        pin_identities(&update, &targets)?;
        targets
    } else {
        Vec::new()
    };
    if let Some(edits) = &update.feishu_scopes {
        next = match apply_scope_edits(&state, &saved, next, edits, update.general_enabled).await {
            Ok(next) => next,
            Err(failure) => return Err(failure),
        };
    }
    apply_general_files(&update, &saved, &mut next)?;
    // The proof may only narrow what the request asked for in names, never
    // the authority (it proves the same IDs); the set of start targets is
    // the one decided above. A binding the edits turn out not to change
    // (a reorder, an identical set) is dropped here, before anything starts.
    let targets = if update.save_and_connect {
        // The settled targets carry the scope the proof left (a new bot's
        // requested group audience, proven IDs in place of the request's),
        // so activation checks the authority that was just saved. Only a
        // binding that was a requested target with the same App ID is kept:
        // the identity pin covered exactly that pair.
        start_targets(&saved, &next)
            .into_iter()
            .filter(|settled| {
                targets.iter().any(|pinned| {
                    pinned.profile == settled.profile && pinned.app_id == settled.app_id
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let worker = state.clone();
    let key = id.to_owned();
    let candidate = next.clone();
    let previous = update.previous;
    let revoked = match tokio::task::spawn_blocking(move || {
        persist(&worker, &key, epoch, &previous, &candidate)
    })
    .await
    {
        Ok(Ok(result)) => result,
        Ok(Err(failure)) => return Err(failure),
        Err(_) => return Err(UNAVAILABLE),
    };
    // Dropping a revoked binding aborts its task and kills its process group.
    drop(revoked);
    // A plain save never starts a connection: a binding the user just added,
    // and one whose child exited, both show as "saved, not running" and the
    // user connects it with the panel's explicit action (see `recover`). A
    // child that is running keeps running across a save that leaves its
    // binding unchanged.
    if !targets.is_empty() {
        connect_targets(&state, id, epoch, targets).await;
    }
    let profiles = match feishu_process::profiles().await {
        Ok(profiles) => (profiles, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    Ok(projection(&state, id, epoch, profiles.0, profiles.1))
}

/// Start targets of one opted-in save: at most this many, so the save's
/// activations stay bounded whatever the number of bindings.
const MAX_CONNECTS_PER_SAVE: usize = 4;

/// More start targets than one save may activate: refused before anything is
/// written, with a code the panel can act on (connect the rest by hand).
fn check_connect_limit(targets: &[StartTarget]) -> Result<(), Failure> {
    if targets.len() > MAX_CONNECTS_PER_SAVE {
        Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_connect_limit"))
    } else {
        Ok(())
    }
}

/// One binding an opted-in save will start after it is saved.
struct StartTarget {
    profile: String,
    app_id: String,
    scope: FeishuScope,
}

/// The bindings of `next` that are start targets judged against `saved`:
/// present with a verified App ID and a valid scope, and either absent from
/// `saved` or saved with a different App ID or audience. A binding that is
/// unchanged is never a target, whether its child runs or not. Used for the
/// requested set (before the proof) and the settled set (after it).
fn start_targets(
    saved: &ExternalAccessSettings,
    next: &ExternalAccessSettings,
) -> Vec<StartTarget> {
    next.feishu_bindings()
        .into_iter()
        .filter_map(|binding| {
            let app_id = binding.app_id?;
            let changed = saved.feishu_binding(&binding.profile).is_none_or(|old| {
                old.app_id.as_deref() != Some(app_id.as_str()) || old.scope != binding.scope
            });
            (changed && binding.scope.valid()).then_some(StartTarget {
                profile: binding.profile,
                app_id,
                scope: binding.scope,
            })
        })
        .collect()
}

/// The start targets of an opted-in save as the request asks for them,
/// decided before the group proof: every binding the list adds (already
/// resolved to an App ID by `list_settings`, so a new private-only bot is a
/// target too) and every retained binding a scope edit asks to change (its
/// requested audience differs from the saved one; a reorder or an identical
/// set asks for no change). A target without a verified App ID or with an
/// invalid scope is not a target: it is saved, not started, as before.
fn requested_start_targets(
    update: &Update,
    saved: &ExternalAccessSettings,
    next: &ExternalAccessSettings,
) -> Result<Vec<StartTarget>, Failure> {
    let mut targets: Vec<StartTarget> = start_targets(saved, next);
    if let Some(edits) = &update.feishu_scopes {
        for edit in edits {
            let Some(binding) = next.feishu_binding(&edit.profile) else {
                continue;
            };
            if !edit.scope.valid() {
                continue;
            }
            // A profile the list just adds is a target whatever scope the
            // edit names; the edit's audience is the one about to be saved.
            // A retained binding is a target only when the edit changes its
            // saved audience.
            let requested_change = saved.feishu_binding(&edit.profile).is_none_or(|old| {
                old.app_id.as_deref() != binding.app_id.as_deref()
                    || !same_audience(&old.scope, &edit.scope)
            });
            if !requested_change {
                continue;
            }
            let Some(app_id) = binding.app_id else {
                continue;
            };
            match targets
                .iter_mut()
                .find(|target| target.profile == edit.profile)
            {
                Some(target) => target.scope = edit.scope.clone(),
                None => targets.push(StartTarget {
                    profile: edit.profile.clone(),
                    app_id,
                    scope: edit.scope.clone(),
                }),
            }
        }
    }
    Ok(targets)
}

/// Pin every start target to the App ID the user saw, compared with the App
/// ID the Host is about to save for it (the fresh resolution for a profile
/// the list adds, the saved one for a binding an edit changes): a missing
/// entry or a different one stops the save before any proof or write.
fn pin_identities(update: &Update, targets: &[StartTarget]) -> Result<(), Failure> {
    for target in targets {
        if expected_app_id(update, &target.profile)? != target.app_id {
            return Err((StatusCode::CONFLICT, "feishu_profile_mismatch"));
        }
    }
    Ok(())
}

/// Under `save_and_connect`, refuse a PUT that names no binding at all: a
/// General-flags-only edit has nothing to connect, and a silent no-op would
/// hide a client that lost its binding fields.
fn save_and_connect_names_bindings(update: &Update, requested: &Requested) -> Result<(), Failure> {
    if update.feishu_scopes.is_some() || matches!(requested, Requested::List(_)) {
        Ok(())
    } else {
        Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "save_and_connect_without_bindings",
        ))
    }
}

/// The App ID the user saw for `profile`, or the code that stops the save.
fn expected_app_id<'a>(update: &'a Update, profile: &str) -> Result<&'a str, Failure> {
    update
        .expected_app_ids
        .as_ref()
        .and_then(|expected| expected.get(profile))
        .map(String::as_str)
        .ok_or((StatusCode::UNPROCESSABLE_ENTITY, "feishu_app_id_expected"))
}

/// Start every target through the verified activation path, one after the
/// other, each under the save's permit. A start that fails is saved (the
/// settings are already durable) and recorded on its row like a failed
/// panel Connect, so the user retries it from there; nothing is rolled back.
async fn connect_targets(state: &AppState, id: &str, epoch: u64, targets: Vec<StartTarget>) {
    for target in targets {
        let started = Instant::now();
        let outcome = match activate(
            state,
            id,
            epoch,
            &target.profile,
            &target.app_id,
            None,
            &target.scope,
        )
        .await
        {
            Ok(()) => Outcome::Ok,
            Err(reason) => {
                if reason != "external_access_conflict" {
                    record_activation_failure(state, id, epoch, &target.profile, reason);
                }
                Outcome::Code(reason)
            }
        };
        note(
            state,
            "external_access_connect",
            Some(id),
            outcome,
            started,
            None,
        );
    }
}

/// Keep the reason a binding did not start so the projection can show it per
/// binding. The record lives outside the hot table: no child, no token, not
/// scanned by the tick or authorization, and it claims no App ID.
fn record_activation_failure(
    state: &AppState,
    id: &str,
    epoch: u64,
    profile: &str,
    reason: &'static str,
) {
    // The lock order every path shares (MEM → sessions → table), held from
    // the check through the write, so a delete that began before this write
    // leaves no entry behind, one that begins after it clears it, and a
    // concurrent claim never waits on this while this waits on the claim.
    let Ok(live_epoch) = state.mem_epoch.read() else {
        return;
    };
    let Ok(sessions) = state.sessions.lock() else {
        return;
    };
    let Some(mut table) = state.external_access.locked() else {
        return;
    };
    let still_saved = sessions.get(id).is_some_and(|session| {
        *live_epoch == epoch
            && !table.deleting.contains(id)
            && session.external_access.feishu_binding(profile).is_some()
    });
    if still_saved {
        Runtime::record_failure_in(
            &mut table,
            Key::new(id, profile),
            FailureRecord {
                epoch,
                reason,
                recorded_at: Instant::now(),
            },
        );
    }
}

// The initial restored MEM only. Refreshes, other tabs and later MEM switches
// must not produce another prompt or authorize a different saved binding.
pub(super) fn guidance(
    settings: &ExternalAccessSettings,
    inherited_enabled: bool,
) -> agent_core::ExternalReplyGuidance {
    agent_core::ExternalReplyGuidance {
        external: general_enabled(settings, inherited_enabled),
        feishu: settings.feishu_binding_count() > 0,
    }
}

/// One claim of the connection list: the rows the user may approve and the
/// verified identity each row was shown with. A row is offered while it is
/// saved with an App ID and has no running child. The claim is rebuilt on
/// every request from the saved settings (cold start and runtime share one
/// path); a ticket names one claim, and each row is started on its own.
/// Rows one claim may offer. A saved binding beyond it refuses the claim as
/// a whole: a partial list would hide bindings the user cannot see.
const RECOVERY_ROWS: usize = 4096;

struct Recovery {
    /// The exact saved authority and resolved owner shown in the claim.
    pending: HashMap<Key, RecoveryApproval>,
    ticket: Option<String>,
}

struct RecoveryApproval {
    binding: FeishuBinding,
    owner_scope: Option<String>,
}

/// Why a client asked for the list. `Auto` is the startup/reconnect prompt:
/// only a binding the user had connected and lost, and nothing else, so a
/// healthy Agent, a General-API-only Agent, a binding that never connected
/// and one the user stopped never produce a dialog. `Manual` is the
/// settings panel's "Connect": every saved binding without a running child,
/// exactly as before. The two never share a ticket, so a silent automatic
/// claim from a second client cannot invalidate the list a first client is
/// about to confirm by hand.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::server) enum Purpose {
    Auto,
    #[default]
    Manual,
}

impl Purpose {
    fn ticket_prefix(self) -> &'static str {
        match self {
            Self::Auto => "reconnect-",
            Self::Manual => "recovery-",
        }
    }
}

/// Offer every saved binding that has no running child to the first
/// authorized Web client. Bounded like the claim: at most 4096 rows.
pub(super) fn prepare_recovery(state: &AppState) {
    let Ok(sessions) = state.sessions.lock() else {
        return;
    };
    let mut pending = HashMap::new();
    for (id, session) in sessions.iter() {
        for binding in session.external_access.feishu_bindings() {
            if binding.app_id.is_none() || pending.len() >= RECOVERY_ROWS {
                continue;
            }
            pending.insert(
                Key::new(id, &binding.profile),
                RecoveryApproval {
                    binding,
                    owner_scope: None,
                },
            );
        }
    }
    if let Some(mut table) = state.external_access.locked() {
        table.recovery = Some(Recovery {
            pending,
            ticket: None,
        });
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum RecoveryRequest {
    /// `purpose` is optional for older clients and defaults to `manual`,
    /// which is what they always got: the full list.
    Claim {
        #[serde(default)]
        purpose: Purpose,
    },
    Start {
        ticket: String,
        mem_epoch: u64,
        session_id: String,
        profile: String,
        feishu_scope: Option<FeishuScope>,
    },
}

/// The rows a claim offers right now: saved with an App ID and without a
/// running child, and whether one more such row exists past the cap (the
/// claim is then refused as a whole instead of presenting a partial list).
/// `Auto` narrows that to the bindings the user had connected and lost
/// (the Host's reconnect intent); `Manual` offers all of them. Read under
/// MEM → sessions → table, released before any network call.
fn connectable_rows(
    state: &AppState,
    purpose: Purpose,
) -> Result<(u64, Vec<RecoveryRow>, bool), Failure> {
    let epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let table = state.external_access.locked().ok_or(UNAVAILABLE)?;
    let mut rows = Vec::new();
    let mut overflow = false;
    for (id, session) in sessions.iter() {
        // An Agent whose deletion began is offered nothing, not even a
        // read-only row: its row is going away and must not be voted on.
        // A frozen member is offered nothing either: its bindings stay
        // saved, and start only once the member may work.
        if table.deleting.contains(id) || frozen_failure(session).is_some() {
            continue;
        }
        for binding in session.external_access.feishu_bindings() {
            if binding.app_id.is_none() || !binding.scope.valid() {
                continue;
            }
            // Only a disconnect the user did not choose is asked about: a
            // binding that never connected, one stopped or re-identified by
            // the user, and records from before the intent existed are
            // reachable by hand only.
            if purpose == Purpose::Auto
                && !session
                    .external_access
                    .reconnect_requested(&binding.profile)
            {
                continue;
            }
            let key = Key::new(id, &binding.profile);
            // A running child needs no approval; an entry whose child exited
            // (or that never started) is offered.
            if table
                .bindings
                .get(&key)
                .is_some_and(|b| b.epoch == *epoch && b.listening())
            {
                continue;
            }
            if rows.len() >= RECOVERY_ROWS {
                overflow = true;
                continue;
            }
            rows.push(RecoveryRow {
                key,
                binding,
                display_name: session.display_name.clone(),
                general: general_enabled(&session.external_access, state.agent_api.enabled()),
            });
        }
    }
    Ok((*epoch, rows, overflow))
}

/// One startable row as read under the locks.
struct RecoveryRow {
    key: Key,
    binding: FeishuBinding,
    display_name: String,
    /// The Agent's own effective General API flag, as the dialog shows it.
    general: bool,
}

/// Resolve every offered row outside every lock so the user sees the identity
/// they are approving. A profile that cannot be resolved now is offered with
/// the failure as its reason and cannot be started until it resolves.
async fn resolve_rows(
    state: &AppState,
    purpose: Purpose,
    rows: Vec<RecoveryRow>,
) -> (
    Vec<serde_json::Value>,
    HashMap<Key, RecoveryApproval>,
    HashSet<String>,
) {
    // One listing decides which rows can resolve at all; a profile the CLI
    // does not know is offered as unavailable without a probe of its own.
    let listed = match feishu_process::profiles().await {
        Ok(listed) => listed
            .into_iter()
            .map(|profile| (profile.name, profile.app_id))
            .collect::<HashMap<_, _>>(),
        Err(_) => HashMap::new(),
    };
    let mut items = Vec::new();
    let mut pending = HashMap::new();
    let mut agents_with_feishu = HashSet::new();
    for RecoveryRow {
        key,
        binding,
        display_name,
        general,
    } in rows
    {
        let profile = &binding.profile;
        let Some(app_id) = &binding.app_id else {
            continue;
        };
        let resolved = match listed.get(profile) {
            Some(_) => match feishu_process::resolve(profile).await {
                Ok(identity) => {
                    let label = identity
                        .user_name
                        .clone()
                        .unwrap_or_else(|| short_id(&identity.user_open_id));
                    let scope = result_scope(&identity.app_id, &identity.user_open_id);
                    Some((identity.app_id, label, scope))
                }
                Err(_) => None,
            },
            None => None,
        };
        let mut item = match &resolved {
            Some((verified, _, _)) if verified == app_id => {
                pending.insert(
                    key.clone(),
                    RecoveryApproval {
                        binding: binding.clone(),
                        owner_scope: resolved.as_ref().map(|(_, _, s)| s.clone()),
                    },
                );
                serde_json::Map::from_iter([
                    ("session_id".to_owned(), json!(key.session)),
                    ("display_name".to_owned(), json!(display_name)),
                    ("profile".to_owned(), json!(profile)),
                    ("app_id".to_owned(), json!(app_id)),
                    (
                        "owner".to_owned(),
                        json!(resolved.as_ref().map(|(_, l, _)| l)),
                    ),
                    ("feishu".to_owned(), json!(true)),
                    ("general".to_owned(), json!(general)),
                ])
            }
            _ => serde_json::Map::from_iter([
                ("session_id".to_owned(), json!(key.session)),
                ("display_name".to_owned(), json!(display_name)),
                ("profile".to_owned(), json!(profile)),
                ("app_id".to_owned(), json!(app_id)),
                ("owner".to_owned(), json!(null)),
                ("feishu".to_owned(), json!(true)),
                ("general".to_owned(), json!(general)),
                ("unavailable".to_owned(), json!(true)),
            ]),
        };
        item.insert("scope".into(), scope_projection(&binding));
        agents_with_feishu.insert(key.session.clone());
        items.push(serde_json::Value::Object(item));
    }
    // Agents whose General API is on and that have no Feishu row need no
    // action; the manual list shows them read-only so the user sees why the
    // list appeared. The automatic prompt never does: a healthy General-API
    // Agent is not a disconnect and must stay silent. They never count
    // against the row cap: the cap protects the user's choice among
    // startable rows.
    if purpose == Purpose::Manual {
        if let (Ok(sessions), Some(table)) = (state.sessions.lock(), state.external_access.locked())
        {
            for (id, session) in sessions.iter() {
                if items.len() >= RECOVERY_ROWS + 4096 {
                    break;
                }
                if !table.deleting.contains(id)
                    && !agents_with_feishu.contains(id)
                    && general_enabled(&session.external_access, state.agent_api.enabled())
                {
                    items.push(json!({
                        "session_id": id, "display_name": session.display_name,
                        "profile": null, "feishu": false, "general": true,
                    }));
                }
            }
        }
    }
    (items, pending, agents_with_feishu)
}

/// A stable short label of the verified user when the CLI reports no name.
fn short_id(open_id: &str) -> String {
    let tail: String = open_id
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("…{tail}")
}

/// Rebuild the list, replacing only the ticket for this purpose.
async fn claim_recovery(state: &AppState, purpose: Purpose) -> Result<serde_json::Value, Failure> {
    let (epoch, rows, overflow) = connectable_rows(state, purpose)?;
    // One row too many refuses the whole list: resolving and presenting a
    // part of it would hide bindings the user cannot see.
    let (items, pending, _) = if overflow || (purpose == Purpose::Auto && rows.is_empty()) {
        (Vec::new(), HashMap::new(), HashSet::new())
    } else {
        resolve_rows(state, purpose, rows).await
    };
    // The listing awaited; the world may have moved. Publish only rows whose
    // Agent still exists, is not being deleted, still saves the binding with
    // the same identity, whose connection did not come up meanwhile (another
    // client confirmed it, or the user started it by hand) and — for the
    // automatic prompt — that still holds the reconnect intent (the user
    // may have removed the binding while the list resolved). All under the
    // same MEM epoch, so a delete or a MEM switch that ran during the
    // listing never re-enters the claim it just left.
    let live_epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let mut table = state.external_access.locked().ok_or(UNAVAILABLE)?;
    // A MEM switch during the listing invalidates every row.
    let keep = if *live_epoch != epoch { 0 } else { usize::MAX };
    let still_current = |table: &RuntimeState, key: &Key, app_id: &str, audience: &FeishuScope| {
        !table.deleting.contains(&key.session)
            && sessions.get(&key.session).is_some_and(|session| {
                if frozen_failure(session).is_some() {
                    return false;
                }
                saved_binding_matches(session, &key.profile, app_id, audience)
                    && (purpose == Purpose::Manual
                        || session.external_access.reconnect_requested(&key.profile))
            })
            // A binding that came up while the list was resolving needs no
            // prompt and must not be started a second time.
            && !table
                .bindings
                .get(key)
                .is_some_and(|b| b.epoch == epoch && b.listening())
    };
    let items: Vec<serde_json::Value> = items
        .into_iter()
        .filter(|item| {
            let id = item["session_id"].as_str().unwrap_or_default();
            let key = Key::new(id, item["profile"].as_str().unwrap_or_default());
            !table.deleting.contains(id)
                && sessions
                    .get(id)
                    .is_some_and(|session| frozen_failure(session).is_none())
                && (item["feishu"].as_bool() != Some(true)
                    || item["app_id"].as_str().is_some_and(|app_id| {
                        projected_scope(&item["scope"])
                            .is_some_and(|scope| still_current(&table, &key, app_id, &scope))
                    }))
        })
        .take(keep)
        .collect();
    let pending: HashMap<Key, RecoveryApproval> = pending
        .into_iter()
        .filter(|(key, approval)| {
            *live_epoch == epoch
                && approval
                    .binding
                    .app_id
                    .as_deref()
                    .is_some_and(|app| still_current(&table, key, app, &approval.binding.scope))
        })
        .collect();
    let ticket = token(purpose.ticket_prefix()).map_err(|_| UNAVAILABLE)?;
    match purpose {
        Purpose::Auto => {
            table.reconnect = Some(Recovery {
                pending,
                ticket: Some(ticket.clone()),
            })
        }
        Purpose::Manual => {
            table.recovery = Some(Recovery {
                pending,
                ticket: Some(ticket.clone()),
            })
        }
    }
    drop((table, sessions, live_epoch));
    let mut items = items;
    items.sort_by(|a, b| {
        a["display_name"]
            .as_str()
            .cmp(&b["display_name"].as_str())
            .then_with(|| a["profile"].as_str().cmp(&b["profile"].as_str()))
    });
    Ok(
        json!({"items":items,"ticket":ticket,"mem_epoch":epoch,"limit":MAX_GATEWAYS,"overflow":overflow}),
    )
}

/// Take one row out of the claim. Revalidates the ticket, the MEM epoch, the
/// saved binding (same profile, same App ID) and returns the identity the
/// user approved (App ID and owner scope) for `activate` to re-check.
fn take_scoped_recovery(
    state: &AppState,
    id: &str,
    profile: &str,
    epoch: u64,
    ticket: &str,
    purpose: Purpose,
    confirmed_scope: Option<&FeishuScope>,
) -> Result<(FeishuBinding, Option<String>), Failure> {
    let live = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    if *live != epoch {
        return Err(CONFLICT);
    }
    let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let session = sessions.get(id).ok_or(NOT_FOUND)?;
    let mut table = state.external_access.locked().ok_or(UNAVAILABLE)?;
    // The row may still be in the table while the deletion runs; the gate
    // decides, and a poisoned gate reads as deleting.
    if table.deleting.contains(id) {
        return Err(CONFLICT);
    }
    // Re-read under the same locks what could have changed since the list
    // was shown: the binding is still saved (its App ID is compared with
    // the approved one below, as before), and an automatic start still
    // holds the reconnect intent — the user may have removed or stopped the
    // binding after the prompt appeared.
    if table
        .bindings
        .get(&Key::new(id, profile))
        .is_some_and(|b| b.epoch == epoch && b.listening())
        || session.external_access.feishu_binding(profile).is_none()
        || (purpose == Purpose::Auto && !session.external_access.reconnect_requested(profile))
    {
        return Err(CONFLICT);
    }
    let plan = match purpose {
        Purpose::Auto => table.reconnect.as_mut().ok_or(CONFLICT)?,
        Purpose::Manual => table.recovery.as_mut().ok_or(CONFLICT)?,
    };
    if plan.ticket.as_deref() != Some(ticket) {
        return Err(CONFLICT);
    }
    let key = Key::new(id, profile);
    let approval = plan.pending.get(&key).ok_or(CONFLICT)?;
    let app_id = approval.binding.app_id.as_deref().ok_or(CONFLICT)?;
    let actual = &approval.binding.scope;
    if confirmed_scope.unwrap_or(&FeishuScope::PrivateOnly) != actual
        || !saved_binding_matches(session, profile, app_id, actual)
    {
        return Err(CONFLICT);
    }
    Ok((approval.binding.clone(), approval.owner_scope.clone()))
}

#[cfg(test)]
fn take_recovery(
    state: &AppState,
    id: &str,
    profile: &str,
    epoch: u64,
    ticket: &str,
    purpose: Purpose,
) -> Result<(String, String, Option<String>), Failure> {
    let (binding, owner) = take_scoped_recovery(state, id, profile, epoch, ticket, purpose, None)?;
    Ok((binding.profile, binding.app_id.ok_or(CONFLICT)?, owner))
}

/// Consume one row after its start succeeded: the approval the user gave
/// was for one connection, so a replayed Start for the same row under the
/// same ticket must not start a second child. A failed start consumes
/// nothing (the row can be retried from the same claim).
fn consume_recovery(state: &AppState, id: &str, profile: &str, ticket: &str, purpose: Purpose) {
    if let Some(mut table) = state.external_access.locked() {
        let plan = match purpose {
            Purpose::Auto => table.reconnect.as_mut(),
            Purpose::Manual => table.recovery.as_mut(),
        };
        if let Some(plan) = plan.filter(|plan| plan.ticket.as_deref() == Some(ticket)) {
            plan.pending.remove(&Key::new(id, profile));
        }
    }
}

pub(super) async fn recover(
    State((state, _port)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(request): Json<RecoveryRequest>,
) -> Response {
    if !headers.contains_key(axum::http::header::ORIGIN)
        || !authorized(&state, &AuthQuery { token: None }, &headers, peer)
    {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let started = Instant::now();
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        note(
            &state,
            "external_access_recover",
            None,
            Outcome::Code(CONFLICT.1),
            started,
            None,
        );
        return error(CONFLICT);
    }
    let RecoveryRequest::Start {
        ticket,
        mem_epoch,
        session_id,
        profile,
        feishu_scope,
    } = request
    else {
        let RecoveryRequest::Claim { purpose } = request else {
            unreachable!("a claim is the only other variant");
        };
        return match claim_recovery(&state, purpose).await {
            Ok(body) => {
                let items = body["items"].as_array().map(Vec::len).unwrap_or(0);
                let unavailable = body["items"]
                    .as_array()
                    .map(|rows| rows.iter().filter(|row| row["unavailable"] == true).count())
                    .unwrap_or(0);
                note(
                    &state,
                    "external_access_claim",
                    None,
                    Outcome::Ok,
                    started,
                    Some((items, unavailable)),
                );
                ([("cache-control", "no-store")], Json(body)).into_response()
            }
            Err(e) => {
                note(
                    &state,
                    "external_access_claim",
                    None,
                    Outcome::Code(e.1),
                    started,
                    None,
                );
                error(e)
            }
        };
    };
    let route = "external_access_start";
    let Ok(_update) = state.external_access.update.try_lock() else {
        note(
            &state,
            route,
            known_session(&state, &session_id),
            Outcome::Code("external_access_busy"),
            started,
            None,
        );
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    // The ticket names its own claim by prefix: a start under an automatic
    // ticket is looked up in the automatic plan, never in a manual one.
    let purpose = if ticket.starts_with(Purpose::Auto.ticket_prefix()) {
        Purpose::Auto
    } else {
        Purpose::Manual
    };
    let (approved, owner_scope) = match take_scoped_recovery(
        &state,
        &session_id,
        &profile,
        mem_epoch,
        &ticket,
        purpose,
        feishu_scope.as_ref(),
    ) {
        Ok(triple) => triple,
        Err(e) => {
            note(
                &state,
                route,
                known_session(&state, &session_id),
                Outcome::Code(e.1),
                started,
                None,
            );
            return error(e);
        }
    };
    let Some(app_id) = approved.app_id.as_deref() else {
        return error(CONFLICT);
    };
    let outcome = match activate(
        &state,
        &session_id,
        mem_epoch,
        &profile,
        app_id,
        owner_scope.as_deref(),
        &approved.scope,
    )
    .await
    {
        Ok(()) => {
            consume_recovery(&state, &session_id, &profile, &ticket, purpose);
            Outcome::Ok
        }
        Err(reason) => {
            // A conflict means the Agent's row or its deletion made the start
            // meaningless; recording it could re-create an entry after the
            // deletion cleaned up. Every other reason is worth showing, and
            // the recorder re-checks the gate when it writes.
            if reason != "external_access_conflict" {
                record_activation_failure(&state, &session_id, mem_epoch, &profile, reason);
            }
            Outcome::Code(reason)
        }
    };
    // Which step of the approval failed (resolution, consumer gate, child
    // start) and how long it took: a start that exceeds a budget is
    // indistinguishable from a refused one without the elapsed time.
    note(&state, route, Some(&session_id), outcome, started, None);
    if outcome == Outcome::Ok {
        Json(json!({"feishu_running":true})).into_response()
    } else {
        error((StatusCode::SERVICE_UNAVAILABLE, outcome.label()))
    }
}

/// What the server-level deletion test needs from this module, and nothing
/// more: the same functions the routes call, without HTTP extractors.
#[cfg(test)]
pub(super) mod test_api {
    // The fixtures spawn real Unix children (a shell CLI); the
    // server-level test that uses them is Unix only too.
    #[cfg(unix)]
    pub(in crate::server) use super::tests::FakeCli;
    use super::*;
    pub(in crate::server) use super::{Key, Purpose, RecoveryRequest};

    /// Insert a binding with a live connection for `(id, profile)` under
    /// the given App ID and epoch; returns its child pid. The task serves
    /// for real: when its child ends, it retires the row itself. This is
    /// the adoption done by hand (no manifest checks), through
    /// `insert_binding`, so it claims and releases the registration gate
    /// the way `adopt` does — a test that wants a link held but never
    /// registered uses `live_link` and keeps it.
    #[cfg(unix)]
    pub(in crate::server) fn insert_live_binding(
        state: &AppState,
        id: &str,
        profile: &str,
        app_id: &str,
        epoch: u64,
        link: feishu_link::Link,
    ) -> u32 {
        let pid = link.pid_for_test();
        let key = Key::new(id, profile);
        insert_binding(
            state,
            key,
            Binding {
                app_id: app_id.to_owned(),
                epoch,
                link: Some(link),
            },
        );
        pid
    }

    /// Start a real connection for `(id, profile)` through the same start
    /// path the Connect action uses, against the fake CLI the test installed.
    pub(in crate::server) async fn live_link(
        state: &AppState,
        id: &str,
        profile: &str,
        app_id: &str,
        epoch: u64,
    ) -> feishu_link::Link {
        let binding = state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .and_then(|s| s.external_access.feishu_binding(profile))
            .unwrap_or_else(|| FeishuBinding::private(profile.to_owned(), Some(app_id.to_owned())));
        let identity = feishu_process::resolve(profile).await.unwrap();
        assert_eq!(identity.app_id, app_id);
        let scope = result_scope(app_id, &identity.user_open_id);
        feishu_link::start(
            state,
            &identity,
            id,
            binding,
            &scope,
            epoch,
            |command: &mut tokio::process::Command| {
                command.spawn().map_err(|_| "feishu_gateway_unavailable")
            },
        )
        .await
        .unwrap()
    }

    /// Run the real adoption for `(id, profile)` with a link the test
    /// already holds, the way `activate` does after `start`.
    #[cfg(unix)]
    pub(in crate::server) fn adopt(
        state: &AppState,
        id: &str,
        profile: &str,
        app_id: &str,
        identity_app_id: &str,
        epoch: u64,
        link: feishu_link::Link,
    ) -> Result<(), &'static str> {
        super::adopt(
            state,
            &Key::new(id, profile),
            id,
            epoch,
            profile,
            app_id,
            identity_app_id,
            link,
        )
    }

    /// The liveness the adoption reads, for a link the test holds alone.
    #[cfg(unix)]
    pub(in crate::server) fn link_running(link: &mut feishu_link::Link) -> bool {
        link.is_running()
    }

    /// Whether the task of `(id, profile)` has retired its own row for
    /// good: the link is out of the table (a connection down for an
    /// in-place restore keeps its link, so it is not retired yet) and the
    /// exit is recorded.
    pub(in crate::server) async fn wait_retired(
        state: &AppState,
        id: &str,
        profile: &str,
        epoch: u64,
    ) -> bool {
        wait_retired_for(
            state,
            id,
            profile,
            epoch,
            "feishu_gateway_exited",
            std::time::Duration::from_secs(10),
        )
        .await
    }

    /// `wait_retired` for a row retired with `reason`, with the caller's
    /// deadline: a restore that spends its whole budget before the row is
    /// retired takes longer than the default.
    pub(in crate::server) async fn wait_retired_for(
        state: &AppState,
        id: &str,
        profile: &str,
        epoch: u64,
        reason: &str,
        budget: std::time::Duration,
    ) -> bool {
        let deadline = Instant::now() + budget;
        loop {
            let gone = !state
                .external_access
                .holds_key(&Key::new(id, profile), epoch)
                && state.external_access.binding_failure(id, profile, epoch) == Some(reason);
            if gone || Instant::now() >= deadline {
                return gone;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Whether the task of `(id, profile)` restored its connection after
    /// the child died: the row is running again under the same epoch.
    pub(in crate::server) async fn wait_restored(
        state: &AppState,
        id: &str,
        profile: &str,
        epoch: u64,
    ) -> bool {
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        // First the exit must be seen (the killed child is noticed by the
        // task's own read), then the replacement running: a row that still
        // reads as running right after the kill is the old child.
        let mut seen_down = false;
        loop {
            let running = state.external_access.running_binding(id, profile, epoch);
            if running && seen_down {
                return true;
            }
            seen_down |= !running;
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Whether the Agent's deletion gate is closed, and whether the binding
    /// table is empty: the two facts the server-level deletion test observes.
    pub(in crate::server) fn gate_closed(state: &AppState, id: &str) -> bool {
        state.external_access.is_deleting(id)
    }

    pub(in crate::server) fn bindings_empty(state: &AppState) -> bool {
        state
            .external_access
            .locked()
            .is_none_or(|table| table.bindings.is_empty())
    }

    /// Republish the Agent's projection for a row a test landed directly
    /// (as a settings PUT would have done for a start it adopted).
    pub(in crate::server) fn publish_binding(state: &AppState, key: &Key, epoch: u64) {
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(table) = state.external_access.locked() else {
            return;
        };
        if let Some(session) = sessions.get_mut(&key.session) {
            project_input(state, session, &table, *live_epoch);
        }
        let _ = epoch;
    }

    /// Land a started link in the table directly, as a test fixture:
    /// insert a binding by hand. A binding that carries a live link is the
    /// adoption done by hand, so — under the same table lock — it claims the
    /// registration gate, inserts, then releases the task, the way `adopt`
    /// does; a stub link has no gate and nothing changes for it. A test that
    /// wants a live link held but never registered keeps it and never
    /// inserts it.
    pub(in crate::server) fn insert_binding(state: &AppState, key: Key, binding: Binding) {
        let mut table = state.external_access.locked().unwrap();
        // Claim before the insert, so a refused claim leaves no row behind;
        // release after it, so the task never serves before its row exists.
        if let Some(link) = binding.link.as_ref() {
            if link.claim().is_err() {
                panic!("the fixture link's stream ended before insertion");
            }
        }
        let had_link = binding.link.is_some();
        table.bindings.insert(key.clone(), binding);
        if had_link {
            table
                .bindings
                .get_mut(&key)
                .and_then(|binding| binding.link.as_mut())
                .expect("the binding just inserted carries its link")
                .release();
        }
    }

    pub(in crate::server) fn binding_link_id(state: &AppState, key: &Key) -> Option<u64> {
        state
            .external_access
            .locked()?
            .bindings
            .get(key)?
            .link
            .as_ref()
            .map(feishu_link::Link::id)
    }

    /// The consumer pid of the live link under `key`.
    pub(in crate::server) fn binding_pid(state: &AppState, key: &Key) -> Option<u32> {
        state
            .external_access
            .locked()?
            .bindings
            .get(key)
            .and_then(|b| b.link.as_ref().map(|link| link.pid_for_test()))
    }

    /// Kill the consumer of the live link under `key` from outside (as a
    /// crash would), without reaping it.
    pub(in crate::server) fn kill_binding(state: &AppState, key: &Key) {
        if let Some(mut table) = state.external_access.locked() {
            if let Some(link) = table.bindings.get_mut(key).and_then(|b| b.link.as_mut()) {
                link.kill_for_test();
            }
        }
    }

    /// Take the row under `key` out (the settings PUT that removes a
    /// binding does this) and drop it outside the lock, as production does.
    pub(in crate::server) fn take_binding(state: &AppState, key: &Key) -> bool {
        let taken = state
            .external_access
            .locked()
            .and_then(|mut table| table.bindings.remove(key));
        taken.is_some()
    }

    pub(in crate::server) async fn claim(state: &AppState) -> serde_json::Value {
        claim_recovery(state, Purpose::Manual).await.unwrap()
    }

    pub(in crate::server) fn take(
        state: &AppState,
        id: &str,
        profile: &str,
        epoch: u64,
        ticket: &str,
    ) -> Result<(), Failure> {
        take_recovery(state, id, profile, epoch, ticket, Purpose::Manual).map(|_| ())
    }

    /// Whether the paused start has reached its pause point.
    pub(in crate::server) fn start_is_paused(state: &AppState) -> bool {
        state
            .external_access
            .test_hooks
            .lock()
            .is_ok_and(|hooks| hooks.before_spawn.is_none())
    }

    /// Hold the next in-place restore right after its reap; returns the
    /// sender the test uses to release it.
    pub(in crate::server) fn pause_before_restore(
        state: &AppState,
    ) -> tokio::sync::mpsc::Sender<()> {
        let (send, receive) = tokio::sync::mpsc::channel(1);
        state
            .external_access
            .test_hooks
            .lock()
            .unwrap()
            .before_restore = Some(receive);
        send
    }

    /// Whether the paused restore has reached its pause point.
    pub(in crate::server) fn restore_is_paused(state: &AppState) -> bool {
        state
            .external_access
            .test_hooks
            .lock()
            .is_ok_and(|hooks| hooks.before_restore.is_none())
    }

    pub(in crate::server) fn pause_before_reaction_spawn(
        state: &AppState,
    ) -> tokio::sync::oneshot::Sender<()> {
        let (send, receive) = tokio::sync::oneshot::channel();
        state
            .external_access
            .test_hooks
            .lock()
            .unwrap()
            .before_reaction_spawn = Some(receive);
        send
    }

    pub(in crate::server) fn reaction_spawn_is_paused(state: &AppState) -> bool {
        state
            .external_access
            .test_hooks
            .lock()
            .unwrap()
            .before_reaction_spawn
            .is_none()
    }

    pub(in crate::server) fn outbound_waiters(state: &AppState) -> usize {
        state
            .external_access
            .test_hooks
            .lock()
            .unwrap()
            .outbound_waiters
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// How many connection tasks have waited at their registration gate so
    /// far (a started link whose task peeked at an open stream and waits
    /// for its adoption).
    pub(in crate::server) fn gate_waiters(state: &AppState) -> usize {
        state.external_access.gate_waiters()
    }

    /// Hold the next start right before its child is spawned; returns the
    /// sender the test uses to release it.
    pub(in crate::server) fn pause_before_spawn(state: &AppState) -> tokio::sync::mpsc::Sender<()> {
        let (send, receive) = tokio::sync::mpsc::channel(1);
        state
            .external_access
            .test_hooks
            .lock()
            .unwrap()
            .before_spawn = Some(receive);
        send
    }

    pub(in crate::server) async fn start(state: &AppState, request: RecoveryRequest) -> Response {
        recover(
            State((state.clone(), 0)),
            ConnectInfo("127.0.0.1:40000".parse().unwrap()),
            web_headers_for_test(),
            Json(request),
        )
        .await
    }

    fn web_headers_for_test() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:1".parse().unwrap());
        headers.insert("origin", "http://127.0.0.1:1".parse().unwrap());
        headers
    }
}

#[cfg(test)]
#[path = "../../tests/unit/external_access_tests.rs"]
pub(super) mod tests;
