//! Markdown reading view. comrak parses; ammonia is the final HTML gate.
use super::{
    code,
    reader::{self as page, Reader},
    FileInfo, RichView,
};
use comrak::{
    adapters::{SyntaxHighlightMeta, SyntaxHighlighterAdapter},
    format_html_with_plugins,
    options::Plugins,
    parse_document, Arena, Options,
};
use std::{borrow::Cow, collections::BTreeMap, fmt, path::Path};
use syntect::easy::HighlightLines;

const MAX_MARKDOWN_HTML_BYTES: usize = 2 * 1024 * 1024;
const MAX_CODE_BLOCK_BYTES: usize = 64 * 1024;

pub(super) fn render(reader: Reader, target: &Path, file: &FileInfo) -> axum::response::Response {
    let mut head = match page::read_text_head(target) {
        Ok(head) => head,
        Err(_) => {
            return reader.error(
                axum::http::StatusCode::GONE,
                reader.label("文件已不可读。", "The file is no longer readable."),
            )
        }
    };
    if page::is_binary(&head) {
        return binary_notice(reader, file);
    }
    let source = page::decode_text(&mut head);
    let truncated = head.truncated;

    let mut options = Options::default();
    options.extension.table = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    options.extension.strikethrough = true;
    options.extension.description_lists = true;
    options.render.r#unsafe = false;
    options.render.escape = true;

    let arena = Arena::new();
    let root = parse_document(&arena, &source, &options);
    let mut plugins = Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&MarkdownHighlighter);
    let mut output = LimitedHtml::new(MAX_MARKDOWN_HTML_BYTES);
    let html = if format_html_with_plugins(root, &options, &mut output, &plugins).is_ok() {
        output.finish()
    } else {
        None
    };
    let Some(html) = html else {
        return reader.text(
            target,
            file,
            None,
            Some(RichView::Markdown),
            Some(reader.label(
                "文档过大，按源码显示。",
                "Document is too large; showing source.",
            )),
        );
    };
    let html = sanitize(&html);

    let mut controls = format!(
        r#"<nav><a href="?theme={}&amp;lang={}&amp;view=source">{}</a></nav>"#,
        reader.theme(),
        reader.label("zh", "en"),
        reader.label("查看源码", "View source")
    );
    if truncated {
        controls.push_str(&format!(
            r#"<p class="notice">{}</p>"#,
            reader.label("仅渲染前 1 MiB。", "Rendering the first 1 MiB only.")
        ));
    }
    if source.trim().is_empty() {
        controls.push_str(&format!(
            r#"<p class="notice">{}</p>"#,
            reader.label("文件为空。", "This file is empty.")
        ));
    }
    let body = format!(
        r#"<section tabindex="0" class="viewer" aria-label="{}"><article class="md-body">{html}</article></section>"#,
        reader.label("文档内容", "Document contents")
    );
    reader.document(file, "Markdown", &controls, &body)
}

fn binary_notice(reader: Reader, file: &FileInfo) -> axum::response::Response {
    reader.document(
        file,
        reader.label("二进制", "Binary"),
        "",
        &format!(
            r#"<p class="notice">{}</p>"#,
            reader.label(
                "二进制文件不以文本展示。",
                "Binary files cannot be displayed as text."
            )
        ),
    )
}

fn sanitize(html: &str) -> String {
    ammonia::Builder::default()
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer"))
        .add_tags(["input"])
        .add_tag_attributes("code", ["class"])
        .add_tag_attributes("span", ["class"])
        .add_tag_attributes("pre", ["class"])
        .add_tag_attributes("h1", ["id"])
        .add_tag_attributes("h2", ["id"])
        .add_tag_attributes("h3", ["id"])
        .add_tag_attributes("h4", ["id"])
        .add_tag_attributes("h5", ["id"])
        .add_tag_attributes("h6", ["id"])
        .add_tag_attributes("div", ["id", "class"])
        .add_tag_attributes("sup", ["id", "class"])
        .add_tag_attributes("input", ["type", "checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .clean(html)
        .to_string()
}

struct LimitedHtml {
    out: String,
    cap: usize,
    truncated: bool,
}

impl LimitedHtml {
    fn new(cap: usize) -> Self {
        Self {
            out: String::new(),
            cap,
            truncated: false,
        }
    }

    fn finish(self) -> Option<String> {
        if self.truncated {
            None
        } else {
            Some(self.out)
        }
    }
}

impl fmt::Write for LimitedHtml {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.truncated || self.out.len() + s.len() > self.cap {
            self.truncated = true;
            return Err(fmt::Error);
        }
        self.out.push_str(s);
        Ok(())
    }
}

struct MarkdownHighlighter;

impl SyntaxHighlighterAdapter for MarkdownHighlighter {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        highlight: &SyntaxHighlightMeta<'_>,
    ) -> fmt::Result {
        let source = highlight.code;
        if source.len() > MAX_CODE_BLOCK_BYTES {
            return output.write_str(&super::html_escape(source));
        }
        let Some(syntax) = code::find_syntax_by_token(highlight.lang) else {
            return output.write_str(&super::html_escape(source));
        };
        let set = code::syntax_set();
        let mut highlighter = HighlightLines::new(syntax, code::theme());
        for line in source.split_inclusive(char::from(10)) {
            let (body, newline) = match line.strip_suffix(char::from(10)) {
                Some(body) => {
                    let body = body.strip_suffix(char::from(13)).unwrap_or(body);
                    (body, "\n")
                }
                None => (line, ""),
            };
            let Ok(ranges) = highlighter.highlight_line(body, set) else {
                return output.write_str(&super::html_escape(line));
            };
            for (style, token) in ranges {
                let class = code::ink(style.foreground);
                let escaped = super::html_escape(token);
                if class.is_empty() || token.trim().is_empty() {
                    output.write_str(&escaped)?;
                } else {
                    write!(output, "<span class=\"{class}\">{escaped}</span>")?;
                }
            }
            output.write_str(newline)?;
        }
        Ok(())
    }

    fn write_pre_tag<'s>(
        &self,
        output: &mut dyn fmt::Write,
        _highlight: &SyntaxHighlightMeta<'_>,
        _attributes: BTreeMap<&str, Cow<'s, str>>,
    ) -> fmt::Result {
        output.write_str("<pre class=\"md-pre\">")
    }

    fn write_code_tag<'s>(
        &self,
        output: &mut dyn fmt::Write,
        highlight: &SyntaxHighlightMeta<'_>,
        _attributes: BTreeMap<&str, Cow<'s, str>>,
    ) -> fmt::Result {
        let class = safe_lang_class(highlight.lang);
        if class.is_empty() {
            output.write_str("<code>")
        } else {
            write!(output, "<code class=\"language-{class}\">")
        }
    }
}

fn safe_lang_class(lang: &str) -> &str {
    let bounded = &lang[..lang.len().min(32)];
    if !bounded.is_empty()
        && bounded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+#.-".contains(&b))
    {
        bounded
    } else {
        ""
    }
}
