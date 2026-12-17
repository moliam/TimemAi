use super::{document, read_regular, valid_path, Choice, Settings, SkillLibrary, MAX_DOCUMENT};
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
    let root = roots
        .iter()
        .find(|r| r.path == choice.root && r.available())?;
    let (entry, _) = root.read(&choice.path)?;
    (entry.id == choice.id && entry.name == name).then_some(entry)
}

impl SkillLibrary {
    pub(super) fn roots(&self, cwd: &Path, settings: &Settings) -> Vec<Root> {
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
        if let Ok(cwd) = cwd.canonicalize() {
            for sub in [".claude/skills", ".agents/skills"] {
                add(cwd.join(sub), SkillScope::Project, Some(cwd.clone()));
            }
        }
        if let Some(home) = &self.home {
            for sub in [".claude/skills", ".agents/skills", ".codex/skills"] {
                add(home.join(sub), SkillScope::User, None);
            }
        }
        for root in &settings.custom {
            add(root.clone(), SkillScope::Custom, None);
        }
        roots
    }

    pub(super) fn scan(
        &self,
        cwd: &Path,
        config: &Settings,
        preview_id: Option<&str>,
    ) -> (SkillCatalog, Option<(String, String)>) {
        let mut directories = Vec::new();
        let mut preview = None;
        let mut active = BTreeSet::new();
        let mut files = 0;
        let mut bytes = 0;
        for root in self.roots(cwd, config) {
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
            let selected_paths: BTreeSet<_> = config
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
                entry.enabled = config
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
        let inactive = config
            .choices
            .iter()
            .filter(|(n, c)| c.enabled && !active.contains(*n))
            .map(|(n, _)| n.clone())
            .collect();
        (
            SkillCatalog {
                directories,
                inactive,
                disabled: config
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
