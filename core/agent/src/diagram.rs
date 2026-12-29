//! Static validation is the authority: a source that passes it is a legal
//! drawing. A connected client may additionally decode and paint this exact
//! source in the background and report `render_failed`; the user is never asked
//! to confirm, and a missing or slow client only means the static result stands.
use crate::{ActionRuntime, CoreSessionState, CoreTopic, CoreTopicEvent, HostDecision};
use ring::rand::{SecureRandom, SystemRandom};
use roxmltree::{Document, Node, ParsingOptions};
use rquickjs_core::{Context, Function, Promise, Runtime};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const REVIEW: &str = "core.diagram.review";
pub const RESULT: &str = "core.diagram.result";
pub const PUBLISHED: &str = "core.diagram.published";
pub const MAX_PUBLICATIONS: u8 = 12;
pub(crate) const MAX_DRAWS: u8 = 24;

const SVG: &str = "http://www.w3.org/2000/svg";

fn number(value: &str, low: f64, high: f64) -> bool {
    !value.is_empty()
        && value.len() <= 16
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
        && value
            .parse::<f64>()
            .is_ok_and(|v| (low..=high).contains(&v))
}

fn valid_path(value: &str) -> bool {
    // Bound path complexity and coordinates even for very short scientific notation.
    if value.len() > 4096
        || value
            .bytes()
            .any(|c| !b"MmLlHhVvCcSsQqTtAaZz.,-+ \t\r\n0123456789".contains(&c))
    {
        return false;
    }
    if value
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .filter(|v| !v.is_empty())
        .any(|v| !number(v, 0., 8192.))
    {
        return false;
    }
    let mut draw = false;
    for (i, segment) in svgtypes::PathParser::from(value).enumerate() {
        if i >= 256 || segment.is_err() {
            return false;
        }
        draw |= !matches!(
            segment,
            Ok(svgtypes::PathSegment::MoveTo { .. } | svgtypes::PathSegment::ClosePath { .. })
        );
    }
    draw
}

fn attribute(tag: &str, key: &str, value: &str) -> bool {
    match key {
        "fill" | "stroke" => {
            value == "none"
                || value.strip_prefix('#').is_some_and(|hex| {
                    matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit())
                })
        }
        "stroke-width" => number(value, 0., 64.),
        "opacity" => number(value, 0., 1.),
        "viewBox" if tag == "svg" => true,
        "x" | "y" if matches!(tag, "rect" | "text") => number(value, -4096., 4096.),
        "width" | "height" if tag == "rect" => number(value, 0.01, 4096.),
        "cx" | "cy" if matches!(tag, "circle" | "ellipse") => number(value, -4096., 4096.),
        "r" if tag == "circle" => number(value, 0.01, 4096.),
        "rx" | "ry" if matches!(tag, "rect" | "ellipse") => number(value, 0., 4096.),
        "x1" | "x2" | "y1" | "y2" if tag == "line" => number(value, -4096., 4096.),
        "font-size" if matches!(tag, "g" | "text") => number(value, 6., 128.),
        "font-weight" if matches!(tag, "g" | "text") => matches!(value, "400" | "700"),
        "text-anchor" if matches!(tag, "g" | "text") => matches!(value, "start" | "middle" | "end"),
        "points" if matches!(tag, "polyline" | "polygon") => {
            let mut n = 0;
            for part in value
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|v| !v.is_empty())
            {
                if !number(part, -4096., 4096.) {
                    return false;
                }
                n += 1;
            }
            let min = if tag == "polygon" { 6 } else { 4 };
            (min..=512).contains(&n)
                && n % 2 == 0
                && !value.split(',').any(|part| part.trim().is_empty())
        }
        "d" if tag == "path" => valid_path(value),
        _ => false,
    }
}

fn validate_element(node: Node<'_, '_>, root: Node<'_, '_>) -> Result<(), &'static str> {
    let tag = node.tag_name().name();
    if node.tag_name().namespace() != Some(SVG)
        || node
            .namespaces()
            .any(|ns| ns.name().is_some() || ns.uri() != SVG)
    {
        return Err("use only the default SVG namespace");
    }
    let required: &[&str] = match tag {
        "svg" if node == root => &["viewBox"],
        "g" => &[],
        "rect" => &["width", "height"],
        "circle" => &["r"],
        "ellipse" => &["rx", "ry"],
        "line" => &["x1", "x2", "y1", "y2"],
        "polygon" | "polyline" => &["points"],
        "path" => &["d"],
        "text"
            if node
                .text()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 512) =>
        {
            &["x", "y"]
        }
        _ => {
            return Err(
                "unsupported element or empty text; use simple shapes, groups and short text",
            )
        }
    };
    if node.ancestors().take(12).count() > 10
        || (node != root
            && !node
                .parent_element()
                .is_some_and(|p| matches!(p.tag_name().name(), "g" | "svg")))
    {
        return Err("only svg and g may contain elements; flatten nested groups");
    }
    if required.iter().any(|name| !node.has_attribute(*name)) {
        return Err("missing required geometry attribute");
    }
    for a in node.attributes() {
        if a.namespace().is_some() || !attribute(tag, a.name(), a.value()) {
            return Err(
                "unsupported attribute or invalid value; check path, coordinates and colors",
            );
        }
    }
    Ok(())
}

pub(crate) fn validate(source: &str) -> Result<(u32, u32), String> {
    if source.len() > 16384
        || source.contains("<!")
        || source.contains("<?")
        || source.contains("```")
    {
        return Err(
            "expected raw SVG up to 16 KiB without declarations, comments or fences".into(),
        );
    }
    let doc = Document::parse_with_options(
        source,
        ParsingOptions {
            nodes_limit: 512,
            ..Default::default()
        },
    )
    .map_err(|e| format!("invalid XML at {}", e.pos()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("expected svg root".into());
    }
    let mut count = 0;
    for node in doc.descendants() {
        if node.is_element() {
            count += 1;
            if count > 160 {
                return Err("split the SVG: maximum 160 elements".into());
            }
            validate_element(node, root)
                .map_err(|why| format!("{} at {}", why, doc.text_pos_at(node.range().start)))?;
        } else if node.is_text()
            && !node.text().unwrap_or_default().trim().is_empty()
            && !node
                .parent_element()
                .is_some_and(|p| p.has_tag_name("text"))
        {
            return Err("put labels inside text elements".into());
        }
    }
    let parts: Vec<_> = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split_ascii_whitespace()
        .take(5)
        .collect();
    if let ["0", "0", w, h] = parts.as_slice() {
        if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
            if count > 1
                && (64..=2048).contains(&w)
                && (64..=2048).contains(&h)
                && w * h <= 2_000_000
            {
                return Ok((w, h));
            }
        }
    }
    Err("include visible shapes and viewBox=\"0 0 W H\", 64..2048 each, <=2000000 pixels".into())
}

/// Re-check bounded history projections before restoring full image data.
pub fn confirmed_source(payload: &Value) -> Option<&str> {
    let id = payload["request_id"].as_str()?.strip_prefix("svg_")?;
    if payload["status"] != "confirmed"
        || id.len() != 32
        || !id.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let image = &payload["diagram"];
    let source = image["source"].as_str()?;
    let (w, h) = validate(source).ok()?;
    (image["width"] == w && image["height"] == h).then_some(source)
}

/// Only the automatic render probe may answer: the client either painted the
/// exact source or could not. No user decision, feedback or approval exists.
pub fn valid_reply(decision: HostDecision, payload: &Value) -> bool {
    let Some(data) = payload.as_object() else {
        return false;
    };
    match (decision, payload["result"].as_str()) {
        (HostDecision::Accept, Some("confirmed"))
        | (HostDecision::Decline, Some("render_failed")) => data.len() == 1,
        _ => false,
    }
}

pub(crate) const RENDER_FAILED: &str = "render_failed: the client could not decode or paint visible content. Simplify the drawing or use Mermaid.";

pub(crate) fn probe(
    session: String,
    source: &str,
    (width, height): (u32, u32),
    runtime: &mut dyn ActionRuntime,
) -> Result<CoreTopicEvent, &'static str> {
    let mut nonce = [0u8; 16];
    if SystemRandom::new().fill(&mut nonce).is_err() {
        return Err("review_id_unavailable");
    }
    let id = format!("svg_{:032x}", u128::from_be_bytes(nonce));
    // Not a user decision: the Session keeps running while a connected client
    // paints the source in the background. `safe_default` is the static verdict.
    let event = CoreTopicEvent::new(
        &session,
        CoreTopic::new(REVIEW, json!({"expects_reply":true})),
        CoreSessionState::Running,
        json!({"kind":"diagram_render_probe","request_id":id,"safe_default":"confirmed","request":{"source":source,"width":width,"height":height}}),
    );
    let reply = runtime.request_diagram_review(&event);
    let cancelled = runtime.should_cancel();
    let reply = reply.filter(|r| {
        !cancelled
            && !r.always_allow
            && crate::resolve_topic_reply(&event, None, r).is_ok()
            && valid_reply(r.decision, &r.payload)
    });
    // No client answer (shell, disconnected browser or probe timeout) means the
    // static validation stands; only an explicit render failure overrides it.
    let status = if cancelled {
        "cancelled"
    } else {
        reply
            .as_ref()
            .and_then(|r| r.payload["result"].as_str())
            .unwrap_or("confirmed")
    };
    let verified = if status == "confirmed" && reply.is_none() {
        "static"
    } else if status == "confirmed" {
        "rendered"
    } else {
        "failed"
    };
    Ok(CoreTopicEvent::new(
        session,
        CoreTopic::new(RESULT, json!({})),
        CoreSessionState::Running,
        json!({"request_id":id,"status": if status == "confirmed" { "checked" } else {status}, "verified":verified}),
    ))
}

#[derive(Clone, Copy)]
pub(crate) struct Renderer(pub &'static str);
impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Renderer")
    }
}

impl Renderer {
    fn call<A: for<'js> rquickjs_core::function::IntoArgs<'js>>(
        self,
        function: &str,
        args: A,
        deadline: Instant,
    ) -> rquickjs_core::Result<String> {
        let rt = Runtime::new()?;
        rt.set_memory_limit(48 * 1024 * 1024);
        rt.set_max_stack_size(512 * 1024);
        rt.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
        // Bare QuickJS has no filesystem, timers, DOM, network or module loader.
        Context::full(&rt)?.with(|ctx| {
            ctx.eval::<(), _>(self.0)?;
            let function: Function = ctx.globals().get(function)?;
            let promise: Promise = function.call(args)?;
            promise.finish::<String>()
        })
    }

    pub(crate) fn check(self, source: &str, deadline: Instant) -> rquickjs_core::Result<String> {
        self.call("timemCheck", (source,), deadline)
    }
}

/// The product's bundled Mermaid renderer, with the same sandbox and engine
/// limits as the diagram checker. Returns only the worker's image data URL;
/// callers must not decode it into browser document markup.
pub fn render_mermaid_image(program: &'static str, source: &str, dark: bool) -> Option<String> {
    const PREFIX: &str = "data:image/svg+xml;charset=utf-8,";
    const MAX_IMAGE_BYTES: usize = PREFIX.len() + 3 * 400_000;
    if !valid_mermaid_size(source) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let image = Renderer(program)
        .call("timemRender", (source, dark), deadline)
        .ok()?;
    (Instant::now() < deadline && image.len() <= MAX_IMAGE_BYTES && image.starts_with(PREFIX))
        .then_some(image)
}

#[cfg(test)]
#[path = "../tests/unit/svg_preview_tests.rs"]
mod tests;

pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("art_").is_some_and(|key| {
        key.len() == 32
            && key
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

pub(crate) fn valid_mermaid_size(source: &str) -> bool {
    source.len() <= 36000
        && !source.trim().is_empty()
        && source.encode_utf16().take(12001).count() <= 12000
}
