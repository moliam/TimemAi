//! CSV/TSV reading view. Cells are text; no formula evaluation.
use super::{
    detect, html_escape,
    reader::{self as page, Reader},
    FileInfo, RichView,
};
use std::{fmt::Write as _, path::Path};

const MAX_CSV_ROWS: usize = 2_000;
const MAX_CSV_COLUMNS: usize = 100;
const MAX_CSV_HTML_BYTES: usize = 2 * 1024 * 1024;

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
        return reader.document(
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
        );
    }
    let source = page::decode_text(&mut head);
    let truncated = head.truncated;
    let mut builder = csv::ReaderBuilder::new();
    builder
        .has_headers(false)
        .flexible(true)
        .delimiter(detect::delimiter(target));
    let mut rdr = builder.from_reader(source.as_bytes());
    let mut rows = Vec::new();
    let mut limited = false;
    for record in rdr.records() {
        let Ok(record) = record else { break };
        if rows.len() >= MAX_CSV_ROWS {
            limited = true;
            break;
        }
        let fields: Vec<String> = record.iter().map(str::to_string).collect();
        if fields.len() > MAX_CSV_COLUMNS {
            limited = true;
            break;
        }
        rows.push(fields);
    }
    if rows.is_empty() {
        return source_fallback(reader, target, file);
    }
    let mut html = String::from("<div class=\"csv-wrap\"><table class=\"csv\"><thead><tr>");
    for cell in &rows[0] {
        let _ = write!(html, "<th>{}</th>", html_escape(cell));
    }
    html.push_str("</tr></thead><tbody>");
    for row in &rows[1..] {
        html.push_str("<tr>");
        for cell in row {
            let _ = write!(html, "<td>{}</td>", html_escape(cell));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div>");
    if html.len() > MAX_CSV_HTML_BYTES {
        return source_fallback(reader, target, file);
    }
    let mut controls = format!(
        r#"<nav><a href="?theme={}&amp;lang={}&amp;view=source">{}</a></nav>"#,
        reader.theme(),
        reader.label("zh", "en"),
        reader.label("查看源码", "View source")
    );
    if truncated || limited {
        controls.push_str(&format!(
            r#"<p class="notice">{}</p>"#,
            reader.label("仅显示表格的一部分。", "Showing part of the table.")
        ));
    }
    let body = format!(
        r#"<section tabindex="0" class="viewer csv-view" aria-label="{}">{html}</section>"#,
        reader.label("表格内容", "Table contents")
    );
    reader.document(file, "CSV", &controls, &body)
}

fn source_fallback(reader: Reader, target: &Path, file: &FileInfo) -> axum::response::Response {
    reader.text(
        target,
        file,
        None,
        Some(RichView::Csv),
        Some(reader.label(
            "无法按表格解析，按源码显示。",
            "Could not parse as a table; showing source.",
        )),
    )
}
