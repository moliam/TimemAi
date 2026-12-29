//! Conservative file-type detection. Detection only chooses a readable view;
//! every renderer still treats the bytes as untrusted and falls back to source.
use super::FilePreviewQuery;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileKind {
    Markdown,
    Html,
    Csv,
    Image(&'static str),
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Rendered,
    Source,
}

pub(super) fn kind(path: &Path) -> FileKind {
    if let Some(content_type) = image_content_type(path) {
        return FileKind::Image(content_type);
    }
    match extension(path).as_deref() {
        Some("md" | "markdown") => FileKind::Markdown,
        Some("html" | "htm") => FileKind::Html,
        Some("csv" | "tsv") => FileKind::Csv,
        _ => FileKind::Source,
    }
}

/// `line` means the reader asked for a source position, so it wins over the
/// rich default. An explicit `view` is the only way to override that.
pub(super) fn view(query: &FilePreviewQuery, kind: FileKind) -> View {
    match query.view.as_deref() {
        Some("source") => View::Source,
        Some("rendered") => View::Rendered,
        _ => {
            if query.line.is_some() {
                View::Source
            } else {
                match kind {
                    FileKind::Markdown | FileKind::Html | FileKind::Csv => View::Rendered,
                    _ => View::Source,
                }
            }
        }
    }
}

pub(super) fn delimiter(path: &Path) -> u8 {
    if extension(path).as_deref() == Some("tsv") {
        b'\t'
    } else {
        b','
    }
}

fn extension(path: &Path) -> Option<String> {
    path.extension()?
        .to_str()
        .map(|ext| ext.to_ascii_lowercase())
}

pub(super) fn image_content_type(path: &Path) -> Option<&'static str> {
    match extension(path).as_deref()? {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}
