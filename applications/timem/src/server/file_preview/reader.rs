//! Script-free reader for an already authorized preview. All source text, including
//! highlighted ranges, is escaped. Never reopen a file to guess its language.
use super::{
    code, html_escape, MAX_FILE_DOWNLOAD_BYTES, MAX_IMAGE_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES,
};
use axum::{
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use std::{fmt::Write as _, io::Read, path::Path};

// Bound DOM size independently of bytes (a MiB of newlines is a million rows).
const PREVIEW_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const STATIC_HTML_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const PAGE_LINES: usize = 1200;
const CONTEXT_LINES: usize = 10;

pub(super) struct FileInfo {
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Reader {
    pub light: bool,
    pub zh: bool,
}

impl Reader {
    pub fn label(self, zh: &'static str, en: &'static str) -> &'static str {
        if self.zh {
            zh
        } else {
            en
        }
    }

    pub(super) fn theme(self) -> &'static str {
        if self.light {
            "light"
        } else {
            "dark"
        }
    }

    fn page(self, status: StatusCode, title: &str, content: &str, csp: &'static str) -> Response {
        let page = format!(
            r#"<!doctype html>
<html lang="{}" data-theme="{}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{} · Timem</title><style>{}</style></head><body>{content}</body></html>"#,
            self.label("zh-CN", "en"),
            self.theme(),
            html_escape(title),
            include_str!("preview.css")
        );
        (
            status,
            [
                (header::CACHE_CONTROL, "no-store"),
                (header::CONTENT_SECURITY_POLICY, csp),
            ],
            Html(page),
        )
            .into_response()
    }

    pub fn error(self, status: StatusCode, message: &str) -> Response {
        let title = self.label("无法预览文件", "File preview unavailable");
        self.page(
            status,
            title,
            &format!(
                r#"<main class="error"><h1>{title}</h1><p>{}</p></main>"#,
                html_escape(message)
            ),
            PREVIEW_CSP,
        )
    }

    pub(super) fn document(
        self,
        file: &FileInfo,
        kind: &str,
        controls: &str,
        body: &str,
    ) -> Response {
        self.document_page(file, kind, controls, body, PREVIEW_CSP)
    }

    pub(super) fn static_html(self, file: &FileInfo, controls: &str, body: &str) -> Response {
        self.document_page(file, "HTML", controls, body, STATIC_HTML_CSP)
    }

    fn document_page(
        self,
        file: &FileInfo,
        kind: &str,
        controls: &str,
        body: &str,
        csp: &'static str,
    ) -> Response {
        let name = html_escape(&file.name);
        let path = html_escape(&file.path);
        let download = if file.size <= MAX_FILE_DOWNLOAD_BYTES {
            format!(
                r#"<a class="download" href="?download=true" download><svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5"/></svg>{}</a>"#,
                self.label("下载", "Download")
            )
        } else {
            String::new()
        };
        let content = format!(
            r#"<main>
<header><div class="identity"><h1 title="{path}">{name}</h1>
<div class="meta"><strong>{}</strong><span>{}</span><span>{}</span></div></div>{download}</header>
{controls}{body}</main>"#,
            html_escape(kind),
            size_label(file.size),
            self.label("只读", "Read only")
        );
        self.page(StatusCode::OK, &file.name, &content, csp)
    }

    pub fn image(self, file: &FileInfo) -> Response {
        let body = if file.size <= MAX_IMAGE_PREVIEW_BYTES {
            format!(
                r#"<a class="image" href="?raw=true" title="{}"><img src="?raw=true" alt="{}"></a>"#,
                self.label("查看原图", "Open original image"),
                html_escape(&file.name)
            )
        } else {
            format!(
                "<p class=\"notice\">{}</p>",
                self.label(
                    "图片超出 16 MiB 预览上限。",
                    "Image exceeds the 16 MiB preview limit."
                )
            )
        };
        self.document(file, self.label("图片", "Image"), "", &body)
    }

    pub fn text(
        self,
        target: &Path,
        file: &FileInfo,
        line: Option<u32>,
        rich: Option<RichView>,
        fallback_notice: Option<&'static str>,
    ) -> Response {
        let mut head = match read_text_head(target) {
            Ok(head) => head,
            Err(_) => {
                return self.error(
                    StatusCode::GONE,
                    self.label("文件已不可读。", "The file is no longer readable."),
                )
            }
        };
        if is_binary(&head) {
            return self.document(
                file,
                self.label("二进制", "Binary"),
                "",
                &format!(
                    "<p class=\"notice\">{}</p>",
                    self.label(
                        "二进制文件不以文本展示。",
                        "Binary files cannot be displayed as text."
                    )
                ),
            );
        }
        let text = decode_text(&mut head);
        let truncated = head.truncated;
        let total = text.lines().count();
        let requested = line.unwrap_or(1) as usize;
        let valid = (1..=total).contains(&requested);
        // Include context on both sides, even at a page boundary.
        let page = if valid {
            (requested - 1) / PAGE_LINES
        } else {
            0
        };
        let start = (page * PAGE_LINES).saturating_sub(CONTEXT_LINES);
        let end = total.min((page + 1) * PAGE_LINES + CONTEXT_LINES);
        let mut notice = String::new();
        if let Some(message) = fallback_notice {
            notice.push_str(message);
        }
        if truncated {
            notice.push_str(self.label("仅预览前 1 MiB。", "Showing the first 1 MiB only. "));
        }
        if file.size > MAX_FILE_DOWNLOAD_BYTES {
            notice.push_str(self.label(
                "文件超过 64 MiB，无法下载。",
                "File exceeds the 64 MiB download limit. ",
            ));
        }
        if line.is_some() && !valid {
            notice.push_str(self.label(
                "目标行不在预览范围内。",
                "Requested line is outside this preview. ",
            ));
        }
        if total == 0 {
            notice.push_str(self.label("文件为空。", "This file is empty."));
        }
        let (language, rows, limited) = code::render_lines(target, &text, start, end);
        if limited {
            notice.push_str(self.label(
                "部分内容因高亮预算限制按纯文本显示。",
                "Some lines are shown without syntax colors due to preview limits.",
            ));
        }
        let mut controls = String::from("<nav>");
        if let Some(view) = rich {
            let label = match view {
                RichView::Markdown | RichView::Html => self.label("阅读文档", "Read document"),
                RichView::Csv => self.label("表格视图", "Table view"),
            };
            let _ = write!(
                controls,
                r#"<a href="?theme={}&amp;lang={}&amp;view=rendered">{label}</a>"#,
                self.theme(),
                self.label("zh", "en")
            );
        }
        if start > 0 {
            self.page_link(
                &mut controls,
                page * PAGE_LINES,
                self.label("上一页", "Previous"),
            );
        }
        let count = if total > PAGE_LINES {
            format!("{}–{end} / {total}", start + 1)
        } else {
            total.to_string()
        };
        let _ = write!(
            controls,
            "<span>{count}{} {}</span>",
            if truncated { "+" } else { "" },
            self.label("行", if total == 1 { "line" } else { "lines" })
        );
        if end < total {
            self.page_link(
                &mut controls,
                (page + 1) * PAGE_LINES + 1,
                self.label("下一页", "Next"),
            );
        }
        if line.is_some() && valid {
            let _ = write!(
                controls,
                r##"<a class="jump" href="#L{requested}">L{requested}</a>"##
            );
        }
        let _ = write!(
            controls,
            r#"<label><input type="checkbox" id="wrap" checked>{}</label></nav>"#,
            self.label("自动换行", "Wrap lines")
        );
        if !notice.is_empty() {
            let _ = write!(controls, "<p class=\"notice\">{notice}</p>");
        }
        let body = format!(
            r#"<section tabindex="0" class="viewer" aria-label="{}"><div class="rows" style="--digits:{}ch">{rows}</div></section>"#,
            self.label("文件内容", "File contents"),
            end.to_string().len().max(2)
        );
        self.document(
            file,
            language.unwrap_or(self.label("纯文本", "Plain text")),
            &controls,
            &body,
        )
    }

    pub(super) fn page_link(self, out: &mut String, line: usize, label: &str) {
        let _ = write!(
            out,
            r#"<a href="?theme={}&amp;lang={}&amp;line={line}&amp;view=source#L{line}">{label}</a>"#,
            self.theme(),
            self.label("zh", "en")
        );
    }
}

#[derive(Clone, Copy)]
pub(super) enum RichView {
    Markdown,
    Html,
    Csv,
}

pub(super) struct TextHead {
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

pub(super) fn read_text_head(target: &Path) -> std::io::Result<TextHead> {
    let file = std::fs::File::open(target)?;
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.take(MAX_TEXT_PREVIEW_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let truncated = size > MAX_TEXT_PREVIEW_BYTES || bytes.len() as u64 > MAX_TEXT_PREVIEW_BYTES;
    bytes.truncate(MAX_TEXT_PREVIEW_BYTES as usize);
    Ok(TextHead { bytes, truncated })
}

pub(super) fn is_binary(head: &TextHead) -> bool {
    head.bytes.contains(&0)
}

pub(super) fn decode_text(head: &mut TextHead) -> String {
    if head.truncated {
        // Remove only an incomplete final UTF-8 sequence, not a real U+FFFD.
        if let Err(err) = std::str::from_utf8(&head.bytes) {
            if err.error_len().is_none() {
                head.bytes.truncate(err.valid_up_to());
            }
        }
    }
    String::from_utf8_lossy(&head.bytes).into_owned()
}

fn size_label(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / 1048576.0)
    } else if n >= 1024 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}
