//! Script-free reader for an already authorized preview. All source text, including
//! highlighted ranges, is escaped. Never reopen a file to guess its language.
use super::{
    html_escape, MAX_FILE_DOWNLOAD_BYTES, MAX_IMAGE_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES,
};
use axum::{
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use std::{fmt::Write as _, io::Read, path::Path, sync::OnceLock};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
};

// Bound DOM size independently of bytes (a MiB of newlines is a million rows).
const PAGE_LINES: usize = 1200;
const CONTEXT_LINES: usize = 10;
const MAX_SYNTAX_LINE_BYTES: usize = 4096;
const MAX_SYNTAX_BYTES: usize = 256 * 1024;
const MAX_COLORED_RUNS: usize = 40_000;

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

    fn theme(self) -> &'static str {
        if self.light {
            "light"
        } else {
            "dark"
        }
    }

    fn page(self, status: StatusCode, title: &str, content: &str) -> Response {
        let page = format!(
            r#"<!doctype html>
<html lang="{}" data-theme="{}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{} · Timem</title><style>{}</style></head><body>{content}</body></html>"#,
            self.label("zh-CN", "en"),
            self.theme(),
            html_escape(title),
            include_str!("file_preview.css")
        );
        (status, [
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"),
        ], Html(page)).into_response()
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
        )
    }

    fn document(self, file: &FileInfo, kind: &str, controls: &str, body: &str) -> Response {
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
        self.page(StatusCode::OK, &file.name, &content)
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

    pub fn text(self, target: &Path, file: &FileInfo, line: Option<u32>) -> Response {
        let mut head = Vec::new();
        if std::fs::File::open(target)
            .and_then(|f| f.take(MAX_TEXT_PREVIEW_BYTES).read_to_end(&mut head))
            .is_err()
        {
            return self.error(
                StatusCode::GONE,
                self.label("文件已不可读。", "The file is no longer readable."),
            );
        }
        if head.contains(&0) {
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
        let truncated = file.size > MAX_TEXT_PREVIEW_BYTES;
        if truncated {
            // Remove only an incomplete final UTF-8 sequence, not a real U+FFFD.
            if let Err(err) = std::str::from_utf8(&head) {
                if err.error_len().is_none() {
                    head.truncate(err.valid_up_to());
                }
            }
        }
        let text = String::from_utf8_lossy(&head);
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
        let (language, rows, limited) = render_lines(target, &text, start, end);
        if limited {
            notice.push_str(self.label(
                "部分内容因高亮预算限制按纯文本显示。",
                "Some lines are shown without syntax colors due to preview limits.",
            ));
        }
        let mut controls = String::from("<nav>");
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

    fn page_link(self, out: &mut String, line: usize, label: &str) {
        let _ = write!(
            out,
            r#"<a href="?theme={}&amp;lang={}&amp;line={line}#L{line}">{label}</a>"#,
            self.theme(),
            self.label("zh", "en")
        );
    }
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

fn syntax_for<'a>(set: &'a SyntaxSet, path: &Path, text: &str) -> Option<&'a SyntaxReference> {
    // Unlike find_syntax_for_file, probing the in-memory head never reads past
    // the preview cap, even on an unknown extension with no line endings.
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| set.find_syntax_by_extension(name))
        .or_else(|| {
            path.extension()?
                .to_str()
                .and_then(|ext| set.find_syntax_by_extension(ext))
        })
        .or_else(|| {
            text.lines()
                .next()
                .filter(|s| s.len() <= MAX_SYNTAX_LINE_BYTES)
                .and_then(|s| set.find_syntax_by_first_line(s))
        })
        .filter(|syntax| syntax.name != set.find_syntax_plain_text().name)
}

// Map the embedded base16 syntax palette to reader tokens. The same grammar
// scopes get contrasting foregrounds in both themes, including on :target.
fn ink(color: Color) -> &'static str {
    match (color.r, color.g, color.b) {
        (0x65, 0x73, 0x7e) | (0x4f, 0x5b, 0x66) => "comment",
        (0xb4, 0x8e, 0xad) => "keyword",
        (0xa3, 0xbe, 0x8c) | (0xa6, 0xe2, 0x2e) => "string",
        (0xd0, 0x87, 0x70) | (0xab, 0x79, 0x67) => "constant",
        (0x8f, 0xa1, 0xb3) | (0x96, 0x7e, 0xfb) => "function",
        (0xeb, 0xcb, 0x8b) => "type",
        (0x96, 0xb5, 0xb4) => "operator",
        (0xbf, 0x61, 0x6a) | (0xf9, 0x26, 0x72) => "variable",
        _ => "",
    }
}

fn render_lines(
    path: &Path,
    text: &str,
    start: usize,
    end: usize,
) -> (Option<&'static str>, String, bool) {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let set = SYNTAXES.get_or_init(two_face::syntax::extra_no_newlines);
    let syntax = syntax_for(set, path, text);
    let theme = THEMES
        .get_or_init(ThemeSet::load_defaults)
        .themes
        .get("base16-ocean.dark");
    let mut parser = syntax.zip(theme).map(|(s, t)| HighlightLines::new(s, t));
    let mut limited = syntax.is_some() && parser.is_none();
    let mut bytes_left = MAX_SYNTAX_BYTES;
    let mut runs_left = MAX_COLORED_RUNS;
    let mut rows = String::new();
    // Warm the state for multiline constructs above the page. Do not parse
    // every preceding page on a deep jump, nor consume the page's budget.
    let warm_start = start.saturating_sub(100);
    let mut warm_bytes = 32 * 1024;
    for (index, source) in text.lines().enumerate().take(end).skip(warm_start) {
        let budget = if index < start {
            &mut warm_bytes
        } else {
            &mut bytes_left
        };
        let ranges = if let Some(highlighter) = &mut parser {
            if source.len() <= MAX_SYNTAX_LINE_BYTES && source.len() <= *budget && runs_left > 0 {
                *budget -= source.len();
                highlighter
                    .highlight_line(source, set)
                    .ok()
                    .filter(|tokens| tokens.len() <= runs_left)
            } else {
                None
            }
        } else {
            None
        };
        if parser.is_some() && ranges.is_none() {
            // A skipped line can change the lexer state. Don't keep painting
            // the rest of the file as a comment or string from before it.
            parser = syntax.zip(theme).map(|(s, t)| HighlightLines::new(s, t));
            limited = true;
        }
        if index < start {
            continue;
        }
        let n = index + 1;
        let _ = write!(
            rows,
            r##"<div class="row" id="L{n}"><a class="number" href="#L{n}" data-line="{n}" aria-label="L{n}" tabindex="-1"></a><code>"##
        );
        if let Some(tokens) = ranges {
            runs_left -= tokens.len();
            for (style, token) in tokens {
                let class = ink(style.foreground);
                let escaped = html_escape(token);
                if class.is_empty() || token.trim().is_empty() {
                    rows.push_str(&escaped);
                } else {
                    let _ = write!(rows, r#"<span class="{class}">{escaped}</span>"#);
                }
            }
        } else {
            rows.push_str(&html_escape(source));
        }
        // An empty grid cell has height but no selectable line break. Keep
        // empty source lines when copying a range across multiple rows.
        if source.is_empty() {
            rows.push_str("<br>");
        }
        rows.push_str("</code></div>");
    }
    (syntax.map(|s| s.name.as_str()), rows, limited)
}
