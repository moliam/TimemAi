//! Static HTML reading, never a served copy of the original document.
use super::{
    html_art::RenderBudget,
    html_images::Images,
    reader::{self as page, Reader},
    FileInfo, RichView,
};
use ammonia::{Builder, Document, UrlRelative, UrlRelativeEvaluate};
use axum::{http::StatusCode, response::Response};
use scraper::{ElementRef, Html, Node, Selector};
use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn render(
    reader: Reader,
    target: &Path,
    roots: &[PathBuf],
    file: &FileInfo,
    line: Option<u32>,
) -> Response {
    let head = match page::read_text_head(target) {
        Ok(head) => head,
        Err(_) => {
            return reader.error(
                StatusCode::GONE,
                reader.label("文件已不可读。", "The file is no longer readable."),
            )
        }
    };
    let fallback = |notice| reader.text(target, file, line, Some(RichView::Html), Some(notice));
    let too_large = reader.label(
        "文档过大，按源码显示。",
        "Document is too large; showing source.",
    );
    if head.truncated {
        return fallback(too_large);
    }
    let Ok(source) = std::str::from_utf8(&head.bytes) else {
        return fallback(reader.label(
            "HTML 阅读视图仅支持 UTF-8，按源码显示。",
            "HTML reading supports UTF-8 only; showing source.",
        ));
    };
    if page::is_binary(&head) {
        return fallback(reader.label("不是可读的 HTML 文本。", "Not readable HTML text."));
    }
    let Some(safe) = render_body(
        source.trim_start_matches('\u{feff}'),
        target,
        roots,
        !reader.light,
    ) else {
        return fallback(too_large);
    };
    let mut controls = format!(
        r#"<nav><a href="?theme={}&amp;lang={}&amp;view=source">{}</a></nav>"#,
        reader.theme(),
        reader.label("zh", "en"),
        reader.label("查看源码", "View source"),
    );
    if safe.trim().is_empty() {
        controls.push_str("<p class=\"notice\">");
        controls.push_str(reader.label("没有可显示的静态内容。", "No static content to display."));
        controls.push_str("</p>");
    }
    let body = format!(
        r#"<section tabindex="0" class="viewer" aria-label="{}"><article class="md-body html-body">{safe}</article></section>"#,
        reader.label("文档内容", "Document contents"),
    );
    reader.static_html(file, &controls, &body)
}

const HTML_NS: &str = "http://www.w3.org/1999/xhtml";
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_HTML_NODES: usize = 24_000;
const MAX_HTML_DEPTH: usize = 96;

fn blocked_subtree(name: &str) -> bool {
    matches!(
        name,
        "audio"
            | "canvas"
            | "embed"
            | "form"
            | "head"
            | "iframe"
            | "math"
            | "noscript"
            | "object"
            | "script"
            | "style"
            | "svg"
            | "template"
            | "title"
            | "video"
            | "xmp"
    )
}

fn render_body(source: &str, target: &Path, roots: &[PathBuf], dark: bool) -> Option<String> {
    let mut html = Html::parse_document(source);
    if html.tree.nodes().take(MAX_HTML_NODES + 1).count() > MAX_HTML_NODES
        || html
            .tree
            .nodes()
            .any(|n| n.ancestors().take(MAX_HTML_DEPTH + 1).count() > MAX_HTML_DEPTH)
    {
        return None;
    }
    let selector = Selector::parse("img, svg, pre").ok()?;
    let template = Html::parse_fragment("<img alt='' src='x'>");
    let img = template
        .select(&Selector::parse("img").ok()?)
        .next()?
        .value()
        .clone();
    let mut images = Images::new(target, roots);
    let mut render_budget = RenderBudget::new();
    let mut replacements = Vec::new();
    let mut sources = Vec::new();
    for el in html.select(&selector) {
        let ns = el.value().name.ns.as_str();
        let name = el.value().name();
        let excluded = el.ancestors().filter_map(ElementRef::wrap).any(|parent| {
            parent.value().name.ns.as_str() != HTML_NS || blocked_subtree(parent.value().name())
        });
        // Clear every author-written source, even in a subtree that should be
        // dropped later. Only ordinary body images can consume file budgets.
        if excluded && name != "img" {
            continue;
        }
        let (alt, src) = match (ns, name) {
            (_, "img") => {
                let src = (!excluded && ns == HTML_NS)
                    .then(|| el.attr("src"))
                    .flatten()
                    .and_then(|reference| images.inline(reference, &mut render_budget));
                (el.attr("alt").unwrap_or("").to_owned(), src)
            }
            (SVG_NS, "svg") => {
                let alt = el.attr("aria-label").unwrap_or("SVG").to_owned();
                let data = render_budget.svg(&el.html());
                (alt, data)
            }
            (HTML_NS, "pre") => {
                let Some(source) = mermaid_source(el) else {
                    continue;
                };
                let Some(src) = render_budget.mermaid(&source, dark) else {
                    continue;
                };
                ("Mermaid".to_owned(), Some(src))
            }
            _ => continue,
        };
        let mut replacement = img.clone();
        let slot = src.map(|src| {
            let index = sources.len();
            sources.push(src);
            index.to_string()
        });
        replacement.attrs.retain_mut(|(attr, value)| {
            if attr.local.as_str() == "alt" {
                *value = alt.as_str().into();
                true
            } else if let Some(slot) = &slot {
                *value = slot.as_str().into();
                true
            } else {
                false
            }
        });
        replacements.push((el.id(), replacement));
    }
    for (id, replacement) in replacements {
        let mut node = html.tree.get_mut(id)?;
        node.insert_before(Node::Element(replacement));
        node.detach();
    }
    // Every active image source is generated by the Host and consumed once.
    // Image elements in an excluded subtree are removed by the final policy.
    let sanitized = policy()
        .url_relative(UrlRelative::Custom(Box::new(GeneratedSources(Mutex::new(
            sources.into_iter().map(Some).collect(),
        )))))
        .clean(&html.html());
    limited_html(sanitized)
}

fn mermaid_source(pre: ElementRef<'_>) -> Option<String> {
    let has_class = |el: ElementRef<'_>, class| {
        el.attr("class").is_some_and(|classes| {
            classes
                .split_ascii_whitespace()
                .any(|candidate| candidate == class)
        })
    };
    let el = if has_class(pre, "mermaid") {
        pre
    } else {
        let mut children = pre
            .children()
            .filter(|n| !matches!(n.value(), Node::Text(text) if text.trim().is_empty()));
        let code = ElementRef::wrap(children.next()?)?;
        if children.next().is_some()
            || code.value().name() != "code"
            || !has_class(code, "language-mermaid")
        {
            return None;
        }
        code
    };
    if el.children().any(|n| !matches!(n.value(), Node::Text(_))) {
        return None;
    }
    Some(el.text().collect())
}

struct GeneratedSources(Mutex<Vec<Option<String>>>);

impl UrlRelativeEvaluate<'static> for GeneratedSources {
    fn evaluate<'url>(&self, value: &'url str) -> Option<Cow<'url, str>> {
        if !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.0
            .lock()
            .ok()?
            .get_mut(value.parse::<usize>().ok()?)?
            .take()
            .map(Cow::Owned)
    }
}

fn policy() -> Builder<'static> {
    let mut builder = Builder::default();
    builder
        .tags(
            [
                "abbr",
                "article",
                "b",
                "blockquote",
                "br",
                "caption",
                "cite",
                "code",
                "dd",
                "del",
                "dfn",
                "div",
                "dl",
                "dt",
                "em",
                "figcaption",
                "figure",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "hr",
                "i",
                "img",
                "ins",
                "kbd",
                "li",
                "mark",
                "ol",
                "p",
                "pre",
                "q",
                "s",
                "samp",
                "section",
                "small",
                "span",
                "strong",
                "sub",
                "sup",
                "table",
                "tbody",
                "td",
                "tfoot",
                "th",
                "thead",
                "tr",
                "u",
                "ul",
                "var",
            ]
            .into_iter()
            .collect(),
        )
        .clean_content_tags(
            [
                "audio", "canvas", "embed", "form", "iframe", "math", "noscript", "object",
                "script", "style", "svg", "template", "title", "video", "xmp",
            ]
            .into_iter()
            .collect(),
        )
        .tag_attributes(
            [
                ("img", ["alt", "src"].into_iter().collect()),
                ("td", ["colspan", "rowspan"].into_iter().collect()),
                ("th", ["colspan", "rowspan", "scope"].into_iter().collect()),
            ]
            .into_iter()
            .collect(),
        )
        .generic_attributes([].into())
        .url_schemes([].into())
        .link_rel(None);
    builder
}

fn limited_html(document: Document) -> Option<String> {
    let mut bytes = Vec::new();
    document.write_to(LimitedHtml(&mut bytes)).ok()?;
    String::from_utf8(bytes).ok()
}

struct LimitedHtml<'a>(&'a mut Vec<u8>);

impl io::Write for LimitedHtml<'_> {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        if chunk.len() > MAX_HTML_BYTES - self.0.len() {
            return Err(io::Error::other("HTML preview budget exceeded"));
        }
        self.0.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
