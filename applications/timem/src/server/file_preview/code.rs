//! Source highlighting shared by the line reader and Markdown code blocks.
use super::html_escape;
use std::{fmt::Write as _, path::Path, sync::OnceLock};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, Theme, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
};

pub(super) const MAX_SYNTAX_LINE_BYTES: usize = 4096;
const MAX_SYNTAX_BYTES: usize = 256 * 1024;
const MAX_COLORED_RUNS: usize = 40_000;

pub(super) fn syntax_set() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_no_newlines)
}

pub(super) fn theme() -> &'static Theme {
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    THEMES
        .get_or_init(ThemeSet::load_defaults)
        .themes
        .get("base16-ocean.dark")
        .expect("syntect ships base16-ocean.dark")
}

pub(super) fn find_syntax_by_token(lang: &str) -> Option<&'static SyntaxReference> {
    if lang.is_empty() {
        None
    } else {
        syntax_set().find_syntax_by_token(lang)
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
pub(super) fn ink(color: Color) -> &'static str {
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

pub(super) fn render_lines(
    path: &Path,
    text: &str,
    start: usize,
    end: usize,
) -> (Option<&'static str>, String, bool) {
    let set = syntax_set();
    let theme = theme();
    let syntax = syntax_for(set, path, text);
    let mut parser = syntax
        .zip(Some(theme))
        .map(|(s, t)| HighlightLines::new(s, t));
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
            parser = syntax
                .zip(Some(theme))
                .map(|(s, t)| HighlightLines::new(s, t));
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
