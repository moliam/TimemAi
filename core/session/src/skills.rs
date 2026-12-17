//! Session selection and package transfer. The caller resolves only live sessions in
//! one memory space and serializes mutations, including the cross-session merge.
use agent_core::session_store::SessionStore;
use std::path::PathBuf;
pub use timem_ui_contract::skills::{SkillAction, SkillResult, SkillTarget};

pub fn execute(
    store: &SessionStore,
    home: Option<PathBuf>,
    session_id: &str,
    action: SkillAction,
    cwd_for: impl Fn(&str) -> Result<PathBuf, String>,
    targets: impl FnOnce(usize) -> Result<(Vec<SkillTarget>, usize), String>,
) -> Result<SkillResult, String> {
    let cwd = cwd_for(session_id)?;
    let library = store.skill_library(session_id, home.clone())?;
    match action {
        SkillAction::EnabledCount => {
            return Ok(SkillResult::EnabledCount {
                count: library.enabled_count(&cwd)?,
            })
        }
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
        SkillAction::Share { target_session_id } => {
            let target_cwd = cwd_for(&target_session_id)?;
            let target = store.skill_library(&target_session_id, home)?;
            let report = library.merge_into(&cwd, &target, &target_cwd)?;
            return Ok(SkillResult::Shared {
                report,
                target_session_id,
            });
        }
        SkillAction::AddDirectory { path } => library.add_directory(&cwd, &path)?,
        SkillAction::RemoveDirectory { path } => library.remove_directory(&path)?,
        SkillAction::Toggle { id, enabled } => library.toggle(&cwd, &id, enabled)?,
        SkillAction::Forget { name } => library.forget(&name)?,
    }
    Ok(SkillResult::Changed)
}
