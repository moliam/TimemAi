//! Session selection and package transfer. The caller resolves only live sessions in
//! one memory space and serializes mutations, including the cross-session merge.
use agent_core::session_store::SessionStore;
pub use agent_core::skills::SkillLocations;
use std::path::PathBuf;
pub use timem_ui_contract::skills::{
    DefaultSkillAction, SkillAction, SkillReloadScope, SkillResult, SkillTarget,
};
use timem_ui_contract::skills::{SkillApplyReport, SkillMerge};

pub fn execute_defaults(
    store: &SessionStore,
    locations: SkillLocations,
    action: DefaultSkillAction,
    all_sessions: impl FnOnce() -> Result<Vec<(String, PathBuf)>, String>,
) -> Result<(SkillResult, bool), String> {
    let library = store.default_skills(locations.clone());
    match action {
        DefaultSkillAction::Scan => {
            return Ok((
                SkillResult::Catalog {
                    catalog: library.catalog()?,
                },
                false,
            ));
        }
        DefaultSkillAction::Content { id } => {
            let (path, text) = library.content(&id)?;
            return Ok((SkillResult::Content { path, text }, false));
        }
        DefaultSkillAction::ApplyAll { revision } => {
            let sessions = all_sessions()?;
            let report = store.apply_default_skills(locations, &revision, &sessions)?;
            return Ok((SkillResult::AppliedAll { report }, false));
        }
        DefaultSkillAction::Toggle { id, enabled } => {
            return Ok((SkillResult::Changed, library.toggle(&id, enabled)?));
        }
        DefaultSkillAction::Forget { name } => library.forget(&name)?,
    }
    Ok((SkillResult::Changed, false))
}

pub fn execute(
    store: &SessionStore,
    locations: impl Into<SkillLocations>,
    session_id: &str,
    action: SkillAction,
    cwd_for: impl Fn(&str) -> Result<PathBuf, String>,
    targets: impl FnOnce(usize) -> Result<(Vec<SkillTarget>, usize), String>,
    group_sessions: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<SkillResult, String> {
    let cwd = cwd_for(session_id)?;
    let locations = locations.into();
    let library = store.skill_library(session_id, locations.clone())?;
    match action {
        SkillAction::EnabledCount => {
            let (count, inactive_count) = library.selection_counts(&cwd)?;
            return Ok(SkillResult::EnabledCount {
                count,
                inactive_count,
            });
        }
        SkillAction::ReloadPreview { id } => {
            let (previous_id, path, text) = library.reload_preview(&cwd, &id)?;
            return Ok(SkillResult::ReloadPreview {
                id,
                previous_id,
                path,
                text,
            });
        }
        SkillAction::ReloadApply { .. } => return Err("skill_reload_scope_required".into()),
        SkillAction::Scan => {
            return Ok(SkillResult::Catalog {
                catalog: library.catalog(&cwd)?,
            })
        }
        SkillAction::Content { id } => {
            let (path, text) = library.content(&cwd, &id)?;
            return Ok(SkillResult::Content { path, text });
        }
        SkillAction::Targets { offset } => {
            let (targets, total) = targets(offset)?;
            return Ok(SkillResult::Targets {
                targets,
                offset,
                total,
            });
        }
        SkillAction::Refresh => {
            let (catalog, recovered) = library.refresh(&cwd)?;
            return Ok(SkillResult::Refreshed { catalog, recovered });
        }
        SkillAction::Share {
            target_session_id,
            repair_stale,
        } => {
            let target_cwd = cwd_for(&target_session_id)?;
            let target = store.skill_library(&target_session_id, locations)?;
            let report = library.merge_into(&cwd, &target, &target_cwd, repair_stale)?;
            return Ok(SkillResult::Shared {
                report,
                target_session_id,
            });
        }
        SkillAction::ShareGroup { repair_stale } => {
            // Resolve every member before the first write so a failed lookup cannot
            // leave a partially merged group.
            let targets = group_sessions()?
                .iter()
                .map(|id| {
                    let target_cwd = cwd_for(id)?;
                    Ok((store.skill_library(id, locations.clone())?, target_cwd))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let mut report = SkillMerge::default();
            for (target, target_cwd) in &targets {
                let merged = library.merge_into(&cwd, target, target_cwd, repair_stale)?;
                report.directories_added += merged.directories_added;
                report.choices_added += merged.choices_added;
                report.kept += merged.kept;
                report.skipped += merged.skipped;
                report.repaired += merged.repaired;
            }
            return Ok(SkillResult::SharedGroup {
                report,
                target_sessions: targets.len(),
            });
        }
        SkillAction::AddDirectory { path } => library.add_directory(&cwd, &path)?,
        SkillAction::RemoveDirectory { path } => library.remove_directory(&path)?,
        SkillAction::Toggle { id, enabled } => library.toggle(&cwd, &id, enabled)?,
        SkillAction::Forget { name } => library.forget(&name)?,
    }
    Ok(SkillResult::Changed)
}

/// The Host supplies only eligible Agents from the active MEM under its
/// global mutation barrier. Validate the initiating pin before any recipient
/// write; one failed recipient does not discard the successful writes.
pub fn reload(
    store: &SessionStore,
    locations: SkillLocations,
    source: (&str, &std::path::Path),
    reviewed: (&str, &str),
    recipients: &[(String, PathBuf)],
) -> Result<(SkillApplyReport, Vec<String>), String> {
    let library = store.skill_library(source.0, locations.clone())?;
    let update = library.reload_begin(source.1, reviewed.0, reviewed.1)?;
    let mut changed = vec![source.0.to_owned()];
    let mut report = SkillApplyReport {
        updated: 1,
        ..Default::default()
    };
    for (id, cwd) in recipients {
        if id == source.0 {
            continue;
        }
        match store
            .skill_library(id, locations.clone())
            .and_then(|target| target.reload_existing(cwd, &update))
        {
            Ok(true) => {
                report.updated += 1;
                changed.push(id.clone());
            }
            Ok(false) => report.unchanged += 1,
            Err(error) => {
                let reason = match error.as_str() {
                    "skill_settings_read" => "skill_settings_read",
                    "skill_settings_write" => "skill_settings_write",
                    "skill_prompt_limit" => "skill_prompt_limit",
                    "skill_stale" => "skill_stale",
                    _ => "skill_reload_target_failed",
                };
                eprintln!("[timem_skill_reload_failed] session_id={id:?} reason={reason}");
                report.failed += 1;
            }
        }
    }
    Ok((report, changed))
}
