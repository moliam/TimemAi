//! The file and frontmatter boundary. Never deserialize a YAML graph or expand aliases.
use ring::digest::{Context, SHA256};
use std::{fs, io::Read, path::Path};
use yaml_rust::parser::{Event, Parser};

pub(super) const MAX_DOCUMENT: usize = 128 * 1024;
const MAX_HEADER: usize = 16 * 1024;

pub(super) fn read_regular(path: &Path, limit: usize) -> Result<String, String> {
    let err = || "skill_file_unavailable".to_string();
    let meta = fs::symlink_metadata(path).map_err(|_| err())?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(err());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|_| err())?;
    if !file.metadata().map_err(|_| err())?.is_file() {
        return Err(err());
    }
    let mut text = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| err())?;
    if text.len() > limit || text.contains('\0') {
        return Err(err());
    }
    Ok(text)
}

/// Bind a toggle to the reviewed version, including a directory link's destination.
pub(super) fn identity(root: &str, path: &str, resolved: &str, text: &str) -> String {
    let mut hash = Context::new(&SHA256);
    for part in [root, path, resolved, text] {
        hash.update(part.as_bytes());
        hash.update(&[0]);
    }
    hash.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn header(text: &str) -> Option<(String, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let (start, rest) = text.split_once('\n')?;
    if start.trim_end() != "---" {
        return None;
    }
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return metadata(&rest[..end]);
        }
        end += line.len();
        if end > MAX_HEADER {
            return None;
        }
    }
    None
}

fn metadata(raw: &str) -> Option<(String, String)> {
    let mut parser = Parser::new(raw.chars());
    let mut key: Option<String> = None;
    let (mut name, mut description) = (None, None);
    let mut depth = 0usize;
    let mut root = false;
    // Stream events so nested metadata (e.g. requires) has no effect on top-level fields.
    for _ in 0..2048 {
        match parser.next().ok()?.0 {
            Event::MappingStart(_) if !root => {
                root = true;
                depth = 1;
            }
            Event::MappingStart(_) | Event::SequenceStart(_) if depth > 0 && depth < 16 => {
                if depth == 1 && matches!(key.take()?.as_str(), "name" | "description") {
                    return None;
                }
                depth += 1;
            }
            Event::MappingEnd | Event::SequenceEnd => depth = depth.checked_sub(1)?,
            Event::Scalar(value, ..) if depth == 1 => {
                let Some(field) = key.take() else {
                    key = Some(value);
                    continue;
                };
                match field.as_str() {
                    "name" if name.is_none() => name = Some(value.trim().to_string()),
                    "description" if description.is_none() => {
                        description = Some(value.split_whitespace().collect::<Vec<_>>().join(" "))
                    }
                    "name" | "description" => return None,
                    _ => (),
                }
            }
            Event::StreamStart | Event::DocumentStart | Event::DocumentEnd => (),
            Event::Scalar(..) if depth > 1 => (),
            Event::StreamEnd if root && depth == 0 => {
                let (name, description) = (name?, description?);
                if name.is_empty()
                    || name.len() > 128
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
                    || description.is_empty()
                    || description.len() > 4096
                    || description.contains(char::is_control)
                {
                    return None;
                }
                return Some((name, description));
            }
            _ => return None,
        }
    }
    None
}
