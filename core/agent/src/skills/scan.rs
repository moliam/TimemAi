use super::{
    builtin, document, read_regular, valid_path, Choice, Settings, SkillLocations, MAX_DOCUMENT,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
};
use timem_ui_contract::skills::{
    SkillCatalog, SkillDirectory, SkillEntry, SkillInactive, SkillInactiveStatus, SkillProvenance,
    SkillScope,
};

const MAX_CHILDREN: usize = 512;
const MAX_FILES: usize = 512;
const MAX_SCAN_BYTES: usize = 12 * 1024 * 1024;
/// Depth of the public plugin trees below their root, measured in
/// directories: `cache/<marketplace>/<plugin>/<version>/` (flattened skill)
/// and `marketplaces/<marketplace>/(plugins|external_plugins)/<plugin>/skills/<skill>/`
/// both fit; the walk stops beyond it.
const MAX_RECURSIVE_DEPTH: usize = 5;

pub(super) struct Root {
    pub path: PathBuf,
    pub scope: SkillScope,
    project: Option<PathBuf>,
    /// Walk subdirectories to a bounded depth; the shallowest `SKILL.md` in a
    /// folder makes that folder a skill and stops the walk below it.
    recursive: bool,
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

    /// Every eligibility rule for a candidate: lexical shape, depth, and the
    /// scope's containment after resolving directory links. The only place
    /// these rules live; `read` and `classify` both go through it.
    fn locate(&self, path: &Path) -> Option<PathBuf> {
        let parts: Vec<Component> = path.strip_prefix(&self.path).ok()?.components().collect();
        if *parts.last()? != Component::Normal("SKILL.md".as_ref()) || !valid_path(path) {
            return None;
        }
        let depth = parts.len() - 1;
        let max_depth = if self.recursive {
            MAX_RECURSIVE_DEPTH
        } else {
            1
        };
        if depth > max_depth
            || !parts
                .iter()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return None;
        }
        // User installs commonly symlink whole directories. Do not follow a file link,
        // a link in an untrusted project outside its root, or a custom-root escape.
        let folder = path.parent()?.canonicalize().ok()?;
        if self.scope != SkillScope::User && !folder.starts_with(self.path.canonicalize().ok()?) {
            return None;
        }
        Some(folder.join("SKILL.md"))
    }

    fn read(&self, path: &Path) -> Option<(SkillEntry, String, PathBuf)> {
        let file = self.locate(path)?;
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
            file,
        ))
    }

    /// The same eligibility and the same checked read, classified instead of
    /// elided. `Invalid` only when a located regular file was read and the
    /// header parser rejected it; anything else stays `Unavailable` and makes
    /// no claim. Never follows a link `locate` refuses.
    fn classify(&self, path: &Path) -> ReadStatus {
        let Some(file) = self.locate(path) else {
            return ReadStatus::Unavailable;
        };
        Self::classify_located(&file)
    }

    fn classify_located(file: &Path) -> ReadStatus {
        match read_regular(file, MAX_DOCUMENT) {
            Ok(text) => match document::header(&text) {
                Some(_) => ReadStatus::Valid,
                None => ReadStatus::Invalid,
            },
            Err(_) => ReadStatus::Unavailable,
        }
    }
}

pub(super) enum ReadStatus {
    Valid,
    Invalid,
    Unavailable,
}

/// Establish that the previously reviewed source is still present but cannot
/// be a Skill. Missing roots/files, failed reads, and changed link targets do
/// not authorize replacement. Check the recorded physical path before reading.
pub(super) fn pinned_source_is_malformed(roots: &[Root], choice: &Choice, reviewed: &Path) -> bool {
    roots
        .iter()
        .find(|root| root.path == choice.root && root.available())
        .and_then(|root| root.locate(&choice.path))
        .is_some_and(|file| {
            file == reviewed && matches!(Root::classify_located(&file), ReadStatus::Invalid)
        })
}

pub(super) fn selected(roots: &[Root], name: &str, choice: &Choice) -> Option<SkillEntry> {
    selected_resolved(roots, name, choice).map(|(entry, _)| entry)
}

/// The current entry a choice still resolves to, with the physical file it
/// was read from. Builtin references have no physical file and no provenance.
pub(super) fn selected_resolved(
    roots: &[Root],
    name: &str,
    choice: &Choice,
) -> Option<(SkillEntry, Option<PathBuf>)> {
    if builtin::is_reference(&choice.root, &choice.path)
        && roots.iter().any(|r| r.scope == SkillScope::Builtin)
    {
        let entry = builtin::entry(choice.path.to_str()?);
        return (entry.id == choice.id && entry.name == name).then_some((entry, None));
    }
    let root = roots
        .iter()
        .find(|r| r.path == choice.root && r.available())?;
    let (entry, _, physical) = root.read(&choice.path)?;
    (entry.id == choice.id && entry.name == name).then_some((entry, Some(physical)))
}

/// Examine just the selected path under the Agent’s existing roots. The
/// old name and lexical source must still resolve to the same eligible file.
pub(super) fn read_choice(
    roots: &[Root],
    name: &str,
    choice: &Choice,
) -> Option<(SkillEntry, String, PathBuf)> {
    let root = roots
        .iter()
        .find(|root| root.path == choice.root && root.available())?;
    let result = root.read(&choice.path)?;
    (result.0.name == name).then_some(result)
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
                    recursive: false,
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
        // Public install trees are user-scope roots that walk deeper; they are
        // added after `add` so the marker can be set on the pushed root.
        let mut recursive = Vec::new();
        for root in &self.recursive_roots {
            if valid_path(root) && seen.insert(root.clone()) {
                recursive.push(root.clone());
            }
        }
        for root in recursive {
            roots.push(Root {
                path: root,
                scope: SkillScope::User,
                project: None,
                recursive: true,
            });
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
                    recursive: false,
                },
            );
        }
        roots
    }
}

/// Bounded walk of one public install subtree. A folder with its own
/// `SKILL.md` is a skill and is not descended into; symlinked directories are
/// followed only through the root's existing canonical-prefix rule in `read`.
/// Returns the number of directories visited; the per-root child cap applies.
fn walk(
    dir: PathBuf,
    depth: usize,
    out: &mut BTreeSet<PathBuf>,
    directory: &mut SkillDirectory,
) -> usize {
    let mut visited = 0usize;
    if depth > MAX_RECURSIVE_DEPTH || out.len() >= MAX_CHILDREN {
        directory.limited |= out.len() >= MAX_CHILDREN;
        return visited;
    }
    let Ok(children) = fs::read_dir(&dir) else {
        return visited;
    };
    for (index, child) in children.enumerate() {
        if index == MAX_CHILDREN {
            directory.limited = true;
            break;
        }
        let Ok(child) = child else {
            directory.skipped += 1;
            continue;
        };
        let Ok(kind) = child.file_type() else {
            continue;
        };
        if !(kind.is_dir() || kind.is_symlink()) {
            continue;
        }
        visited += 1;
        let path = child.path();
        let skill_file = path.join("SKILL.md");
        if skill_file.is_file() {
            out.insert(skill_file);
            continue;
        }
        visited += walk(path, depth + 1, out, directory);
        if out.len() >= MAX_CHILDREN {
            directory.limited = true;
            break;
        }
    }
    visited
}

impl Settings {
    pub(super) fn scan(
        &self,
        roots: &[Root],
        preview_id: Option<&str>,
    ) -> (
        SkillCatalog,
        Option<(String, String)>,
        BTreeMap<String, PathBuf>,
    ) {
        let mut directories = Vec::new();
        let mut preview = None;
        let mut active = BTreeSet::new();
        let mut resolved = BTreeMap::new();
        let mut selected_status: BTreeMap<(PathBuf, PathBuf), ReadStatus> = BTreeMap::new();
        let mut current_at: BTreeMap<(PathBuf, PathBuf), SkillEntry> = BTreeMap::new();
        let mut files = 0;
        let mut bytes = 0;
        for root in roots {
            if root.scope == SkillScope::Builtin {
                let installed = builtin::installed_path();
                let mut entries = Vec::new();
                for uri in builtin::URIS {
                    let mut entry = builtin::entry(uri);
                    entry.enabled = if let Some(off) = &self.builtin_off {
                        !off.iter().any(|item| item == *uri)
                    } else {
                        self.choices.get(&entry.name).is_some_and(|c| {
                            c.enabled
                                && builtin::is_reference(&c.root, &c.path)
                                && c.path.to_str() == Some(*uri)
                                && c.id == entry.id
                        })
                    };
                    if entry.enabled && self.builtin_off.is_none() {
                        active.insert(entry.name.clone());
                    }
                    if *uri == builtin::DIAGRAM {
                        if let Some(path) = installed.as_deref().and_then(Path::to_str) {
                            entry.path = path.to_owned();
                        }
                    }
                    if Some(entry.id.as_str()) == preview_id {
                        preview = builtin::builtin_document(uri, true, true)
                            .map(|text| (entry.path.clone(), text.into()));
                    }
                    entries.push(entry);
                }
                directories.push(SkillDirectory {
                    path: installed
                        .as_deref()
                        .and_then(|p| p.parent()?.parent()?.to_str())
                        .unwrap_or(builtin::ROOT)
                        .to_owned(),
                    scope: SkillScope::Builtin,
                    entries,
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
                let root_is_skill = root.path.join("SKILL.md").is_file();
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
                        let path = child.path();
                        candidates.insert(path.join("SKILL.md"));
                        if root.recursive && !root_is_skill {
                            walk(path, 1, &mut candidates, &mut directory);
                        }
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
                let Some((mut entry, text, physical)) = root.read(&path) else {
                    // A selected path that no longer reads is classified once
                    // here, from the same eligibility `locate` enforces, and
                    // reused below for its inactive row: no second read.
                    if let Some(status) =
                        selected_paths.contains(&path).then(|| root.classify(&path))
                    {
                        selected_status.insert((root.path.clone(), path), status);
                    }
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
                resolved.insert(entry.id.clone(), physical);
                if selected_paths.contains(&path) {
                    current_at.insert((root.path.clone(), path.clone()), entry.clone());
                }
                directory.entries.push(entry);
            }
            directories.push(directory);
        }
        let mut inactive = Vec::new();
        let mut inactive_details = Vec::new();
        for (name, choice) in self
            .choices
            .iter()
            .filter(|(n, c)| c.enabled && !active.contains(*n))
        {
            inactive.push(name.clone());
            // One pass, same Core status as the legacy list: the typed detail
            // only names what can be acted on, and never claims more.
            // Reuse what the scan already observed for this selected path:
            // a valid read put its entry in `current_at`; a failed read was
            // classified once. Nothing is read a second time.
            let root = roots.iter().find(|r| r.path == choice.root);
            let status = match root {
                None => SkillInactiveStatus::Unavailable,
                Some(root) if !root.available() => SkillInactiveStatus::Unavailable,
                Some(root) => match current_at.get(&(root.path.clone(), choice.path.clone())) {
                    Some(entry) if entry.name == *name => SkillInactiveStatus::Changed {
                        current_id: entry.id.clone(),
                    },
                    Some(_) => SkillInactiveStatus::Unavailable,
                    None => match selected_status.get(&(root.path.clone(), choice.path.clone())) {
                        Some(ReadStatus::Invalid) => SkillInactiveStatus::Invalid,
                        _ => SkillInactiveStatus::Unavailable,
                    },
                },
            };
            // A refresh can only recover what it can prove: the exact old
            // id is current again, or the choice recorded where it was read
            // from and that same physical file is the current version.
            let provenance = match (&status, &choice.resolved) {
                (SkillInactiveStatus::Changed { current_id }, _) => {
                    if current_id == &choice.id
                        || resolved
                            .get(current_id)
                            .zip(choice.resolved.as_ref())
                            .is_some_and(|(now, before)| now == before)
                    {
                        SkillProvenance::Proven
                    } else {
                        SkillProvenance::Unproven
                    }
                }
                _ => SkillProvenance::Unproven,
            };
            let reload_eligible = match &status {
                SkillInactiveStatus::Changed { current_id } => {
                    !builtin::is_reference(&choice.root, &choice.path)
                        && resolved.get(current_id).is_some_and(|physical| {
                            choice
                                .resolved
                                .as_ref()
                                .is_none_or(|before| physical == before)
                        })
                }
                _ => false,
            };
            inactive_details.push(SkillInactive {
                name: name.clone(),
                root: choice.root.to_string_lossy().into_owned(),
                path: choice.path.to_string_lossy().into_owned(),
                status,
                provenance,
                reload_eligible,
            });
        }
        (
            SkillCatalog {
                follows_defaults: false,
                default_revision: None,
                directories,
                inactive,
                inactive_details: (!inactive_details.is_empty()).then_some(inactive_details),
                disabled: self
                    .choices
                    .iter()
                    .filter(|(_, c)| !c.enabled)
                    .map(|(n, _)| n.clone())
                    .collect(),
            },
            preview,
            resolved,
        )
    }
}
