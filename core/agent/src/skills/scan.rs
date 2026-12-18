use super::{
    builtin, document, read_regular, valid_path, Choice, Settings, SkillLocations, MAX_DOCUMENT,
};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Component, Path, PathBuf},
};
use timem_ui_contract::skills::{SkillCatalog, SkillDirectory, SkillEntry, SkillScope};

const MAX_CHILDREN: usize = 512;
const MAX_FILES: usize = 512;
const MAX_SCAN_BYTES: usize = 12 * 1024 * 1024;

pub(super) struct Root {
    pub path: PathBuf,
    pub scope: SkillScope,
    project: Option<PathBuf>,
}

impl Root {
    pub fn available(&self) -> bool {
        valid_path(&self.path)
            && self.path.is_dir()
            && self.path.canonicalize().is_ok_and(|real| {
                (self.scope != SkillScope::Custom || self.path == real)
                    && self
                        .project
                        .as_ref()
                        .is_none_or(|cwd| real.starts_with(cwd))
            })
    }

    fn read(&self, path: &Path) -> Option<(SkillEntry, String)> {
        let mut parts = path.strip_prefix(&self.path).ok()?.components();
        if parts.next_back()? != Component::Normal("SKILL.md".as_ref()) || !valid_path(path) {
            return None;
        }
        if let Some(part) = parts.next() {
            if !matches!(part, Component::Normal(_)) || parts.next().is_some() {
                return None;
            }
        }
        // User installs commonly symlink whole directories. Do not follow a file link,
        // a link in an untrusted project outside its root, or a custom-root escape.
        let folder = path.parent()?.canonicalize().ok()?;
        if self.scope != SkillScope::User && !folder.starts_with(self.path.canonicalize().ok()?) {
            return None;
        }
        let file = folder.join("SKILL.md");
        let text = read_regular(&file, MAX_DOCUMENT).ok()?;
        let (name, description) = document::header(&text)?;
        let path = path.to_str()?.to_string();
        let id = document::identity(self.path.to_str()?, &path, file.to_str()?, &text);
        Some((
            SkillEntry {
                id,
                name,
                description,
                path,
                enabled: false,
            },
            text,
        ))
    }
}

pub(super) fn selected(roots: &[Root], name: &str, choice: &Choice) -> Option<SkillEntry> {
    if builtin::is_reference(&choice.root, &choice.path)
        && roots.iter().any(|r| r.scope == SkillScope::Builtin)
    {
        let entry = builtin::entry();
        return (entry.id == choice.id && entry.name == name).then_some(entry);
    }
    let root = roots
        .iter()
        .find(|r| r.path == choice.root && r.available())?;
    let (entry, _) = root.read(&choice.path)?;
    (entry.id == choice.id && entry.name == name).then_some(entry)
}

impl SkillLocations {
    pub(super) fn roots(&self, cwd: Option<&Path>, custom: &[PathBuf]) -> Vec<Root> {
        let mut roots = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add = |path: PathBuf, scope, project| {
            if valid_path(&path) && seen.insert(path.clone()) {
                roots.push(Root {
                    path,
                    scope,
                    project,
                });
            }
        };
        if let Some(cwd) = cwd.and_then(|p| p.canonicalize().ok()) {
            for sub in [".claude/skills", ".agents/skills"] {
                let root = cwd.join(sub);
                // When cwd is HOME, user roots must still allow linked installs.
                if !self.user_roots.contains(&root) {
                    add(root, SkillScope::Project, Some(cwd.clone()));
                }
            }
        }
        for root in &self.user_roots {
            add(root.clone(), SkillScope::User, None);
        }
        for root in custom {
            add(root.clone(), SkillScope::Custom, None);
        }
        if self.bundled {
            let slot = roots
                .iter()
                .position(|r| r.scope == SkillScope::Custom)
                .unwrap_or(roots.len());
            roots.insert(
                slot,
                Root {
                    path: builtin::ROOT.into(),
                    scope: SkillScope::Builtin,
                    project: None,
                },
            );
        }
        roots
    }
}

impl Settings {
    pub(super) fn scan(
        &self,
        roots: &[Root],
        preview_id: Option<&str>,
    ) -> (SkillCatalog, Option<(String, String)>) {
        let mut directories = Vec::new();
        let mut preview = None;
        let mut active = BTreeSet::new();
        let mut files = 0;
        let mut bytes = 0;
        for root in roots {
            if root.scope == SkillScope::Builtin {
                let mut entry = builtin::entry();
                entry.enabled = self.choices.get(&entry.name).is_some_and(|c| {
                    c.enabled && builtin::is_reference(&c.root, &c.path) && c.id == entry.id
                });
                if entry.enabled {
                    active.insert(entry.name.clone());
                }
                let installed = builtin::installed_path();
                if let Some(path) = installed.as_deref().and_then(Path::to_str) {
                    entry.path = path.to_owned();
                }
                if Some(entry.id.as_str()) == preview_id {
                    preview = Some((entry.path.clone(), builtin::TEXT.into()));
                }
                directories.push(SkillDirectory {
                    path: installed
                        .as_deref()
                        .and_then(|p| p.parent()?.parent()?.to_str())
                        .unwrap_or(builtin::ROOT)
                        .to_owned(),
                    scope: SkillScope::Builtin,
                    entries: vec![entry],
                    skipped: 0,
                    limited: false,
                    unavailable: false,
                });
                continue;
            }
            let mut directory = SkillDirectory {
                path: root.path.to_string_lossy().into_owned(),
                scope: root.scope,
                entries: Vec::new(),
                skipped: 0,
                limited: false,
                unavailable: false,
            };
            if !root.available() {
                if root.scope != SkillScope::Custom
                    && matches!(fs::symlink_metadata(&root.path),Err(e) if e.kind()==io::ErrorKind::NotFound)
                {
                    continue;
                }
                directory.unavailable = true;
                directories.push(directory);
                continue;
            }
            // Re-check enabled documents even if discovery is exhausted. They are already
            // bounded by MAX_CHOICES and the same check is performed by prompt rendering.
            let selected_paths: BTreeSet<_> = self
                .choices
                .values()
                .filter(|choice| choice.enabled && choice.root == root.path)
                .map(|choice| choice.path.clone())
                .collect();
            let mut candidates = selected_paths.clone();
            if let Ok(children) = fs::read_dir(&root.path) {
                candidates.insert(root.path.join("SKILL.md"));
                for (index, child) in children.enumerate() {
                    if index == MAX_CHILDREN {
                        directory.limited = true;
                        break;
                    }
                    let Ok(child) = child else {
                        directory.skipped += 1;
                        continue;
                    };
                    if child
                        .file_type()
                        .is_ok_and(|t| t.is_dir() || t.is_symlink())
                    {
                        candidates.insert(child.path().join("SKILL.md"));
                    }
                }
            } else {
                directory.unavailable = true;
            }
            for path in candidates {
                if !selected_paths.contains(&path) {
                    if files >= MAX_FILES || bytes >= MAX_SCAN_BYTES {
                        directory.limited = true;
                        continue;
                    }
                    let meta = match fs::symlink_metadata(&path) {
                        Ok(meta) => meta,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                        Err(_) => {
                            directory.skipped += 1;
                            continue;
                        }
                    };
                    files += 1;
                    // Charge before parsing: an invalid YAML header also costs a file read.
                    if meta.len() > MAX_DOCUMENT as u64 || !meta.is_file() {
                        directory.skipped += 1;
                        continue;
                    }
                    bytes += meta.len() as usize;
                    if bytes > MAX_SCAN_BYTES {
                        directory.limited = true;
                        continue;
                    }
                }
                let Some((mut entry, text)) = root.read(&path) else {
                    directory.skipped += 1;
                    continue;
                };
                entry.enabled = self
                    .choices
                    .get(&entry.name)
                    .is_some_and(|c| c.enabled && c.root == root.path && c.id == entry.id);
                if entry.enabled {
                    active.insert(entry.name.clone());
                }
                if Some(entry.id.as_str()) == preview_id {
                    preview = Some((entry.path.clone(), text));
                }
                directory.entries.push(entry);
            }
            directories.push(directory);
        }
        let inactive = self
            .choices
            .iter()
            .filter(|(n, c)| c.enabled && !active.contains(*n))
            .map(|(n, _)| n.clone())
            .collect();
        (
            SkillCatalog {
                follows_defaults: false,
                default_revision: None,
                directories,
                inactive,
                disabled: self
                    .choices
                    .iter()
                    .filter(|(_, c)| !c.enabled)
                    .map(|(n, _)| n.clone())
                    .collect(),
            },
            preview,
        )
    }
}
