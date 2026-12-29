//! Bounded descendant assets for the HTML reading surface, not a new file route.
use super::{detect, html_art::RenderBudget};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_REFERENCES: usize = 16;
const MAX_IMAGE_BYTES: usize = 512 * 1024;
const MAX_ASSET_BYTES: usize = 1024 * 1024;
const MAX_REFERENCE_BYTES: usize = 1024;
const MAX_COMPONENTS: usize = 16;

pub(super) struct Images<'a> {
    parent: Option<&'a Path>,
    attempts_left: usize,
    bytes_left: usize,
}

impl<'a> Images<'a> {
    pub(super) fn new(document: &'a Path, roots: &[PathBuf]) -> Self {
        let parent = document
            .parent()
            .filter(|parent| roots.iter().any(|root| parent.starts_with(root)));
        Self {
            parent,
            attempts_left: MAX_REFERENCES,
            bytes_left: MAX_ASSET_BYTES,
        }
    }

    pub(super) fn inline(&mut self, reference: &str, render: &mut RenderBudget) -> Option<String> {
        let (content_type, bytes) = self.read(reference)?;
        if content_type == "image/svg+xml" {
            return render.svg(std::str::from_utf8(&bytes).ok()?);
        }
        let name = match content_type {
            "image/png" => "image.png",
            "image/jpeg" if bytes.ends_with(&[0xff, 0xd9]) => "image.jpeg",
            _ => return None,
        };
        if !super::super::agent_api::visual_accepts(name, &bytes) {
            return None;
        }
        Some(format!(
            "data:{content_type};base64,{}",
            STANDARD.encode(bytes)
        ))
    }

    fn read(&mut self, reference: &str) -> Option<(&'static str, Vec<u8>)> {
        self.attempts_left = self.attempts_left.checked_sub(1)?;
        if self.bytes_left == 0 {
            return None;
        }
        let path = self.parent?.join(relative_path(reference)?);
        let content_type = match detect::image_content_type(&path) {
            Some(kind @ ("image/png" | "image/jpeg")) => kind,
            _ if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg")) =>
            {
                "image/svg+xml"
            }
            _ => return None,
        };
        let file = open_regular(&path)?;
        let metadata = file.metadata().ok()?;
        let per_file = if content_type == "image/svg+xml" {
            super::html_art::MAX_SVG_BYTES
        } else {
            MAX_IMAGE_BYTES
        };
        let limit = self.bytes_left.min(per_file);
        if !metadata.is_file() || metadata.len() > limit as u64 {
            return None;
        }
        let mut bytes = Vec::new();
        // Charge bytes actually read, including a changing or invalid file.
        let result = file.take(limit as u64).read_to_end(&mut bytes);
        self.bytes_left -= bytes.len();
        if result.is_err() || bytes.len() as u64 != metadata.len() {
            return None;
        }
        Some((content_type, bytes))
    }
}

// Accept path components, not a general URL. No decoding, drive names,
// alternate streams, queries, fragments, or ambiguous platform separators.
fn relative_path(reference: &str) -> Option<PathBuf> {
    if reference.is_empty()
        || reference.len() > MAX_REFERENCE_BYTES
        || reference.chars().any(|ch| {
            ch.is_control()
                || matches!(
                    ch,
                    '\\' | ':' | '?' | '#' | '%' | '<' | '>' | '"' | '|' | '*'
                )
        })
    {
        return None;
    }
    let mut path = PathBuf::new();
    for (idx, part) in reference.split('/').enumerate() {
        // Permit the ordinary HTML spelling ./images/photo.png.
        if idx == 0 && part == "." {
            continue;
        }
        if idx >= MAX_COMPONENTS || part.is_empty() || part == ".." || part.ends_with(['.', ' ']) {
            return None;
        }
        path.push(part);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

#[cfg(unix)]
fn open_regular(path: &Path) -> Option<File> {
    use std::{
        ffi::CString,
        fs::OpenOptions,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{ffi::OsStrExt, fs::OpenOptionsExt},
        },
        path::Component,
    };

    // Walk from an anchored directory descriptor. Checking a canonical path
    // and reopening it by name would let a changed intermediate directory
    // redirect the read. An asset is never allowed to traverse a symlink.
    let mut components = path.components().peekable();
    if components.next()? != Component::RootDir {
        return None;
    }
    let mut directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open("/")
        .ok()?;
    while let Some(Component::Normal(part)) = components.next() {
        let name = CString::new(part.as_bytes()).ok()?;
        let last = components.peek().is_none();
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if last { 0 } else { libc::O_DIRECTORY };
        // SAFETY: the directory handle and NUL-terminated component are live;
        // on success openat returns a new owned descriptor.
        let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return None;
        }
        let file = unsafe { File::from_raw_fd(fd) };
        if last {
            return Some(file);
        }
        directory = file;
    }
    None
}

#[cfg(windows)]
fn open_regular(path: &Path) -> Option<File> {
    use std::{
        fs::OpenOptions,
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::{Component, Prefix},
    };

    // The canonical document can be on an authorized share; opening its
    // nested images must not issue SMB requests on the document's behalf.
    if !matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_))
    ) {
        return None;
    }

    const SHARE_READ_WRITE: u32 = 0x3;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const REPARSE_POINT: u32 = 0x400;
    // Hold each checked directory without FILE_SHARE_DELETE until the next
    // component is opened. Junctions/name-surrogates are excluded, not followed.
    let options = |path: &Path| {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
            .open(path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        (metadata.file_attributes() & REPARSE_POINT == 0).then_some((file, metadata))
    };
    let mut parents: Vec<_> = path
        .ancestors()
        .skip(1)
        .filter(|part| part.has_root())
        .collect();
    let mut opened = Vec::with_capacity(parents.len());
    while let Some(parent) = parents.pop() {
        let (file, metadata) = options(parent)?;
        if !metadata.is_dir() {
            return None;
        }
        opened.push(file);
    }
    if opened.is_empty() {
        return None;
    }
    let (file, metadata) = options(path)?;
    metadata.is_file().then_some(file)
}

#[cfg(not(any(unix, windows)))]
fn open_regular(_: &Path) -> Option<File> {
    None
}
