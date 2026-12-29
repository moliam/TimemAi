//! Offline diagram rendering for HTML readers. Untrusted SVG is never sent to
//! the browser; the separate Mermaid result comes from the bundled engine.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use resvg::{tiny_skia, usvg};
use roxmltree::{Document, ParsingOptions};

pub(super) const MAX_SVG_BYTES: usize = 128 * 1024;
const MAX_SVG_NODES: u32 = 2_048;
const MAX_SVG_DEPTH: usize = 48;
const MAX_SIDE: u32 = 2_048;
const MAX_SVG_PIXELS: u32 = 1_000_000;
const MAX_RENDERED_IMAGE_BYTES: usize = 512 * 1024;

pub(super) struct RenderBudget {
    svgs_left: u8,
    mermaids_left: u8,
    pixels_left: u32,
    encoded_left: usize,
}

impl RenderBudget {
    pub(super) fn new() -> Self {
        Self {
            svgs_left: 6,
            mermaids_left: 2,
            pixels_left: 2_000_000,
            encoded_left: 1024 * 1024,
        }
    }

    pub(super) fn svg(&mut self, source: &str) -> Option<String> {
        self.svgs_left = self.svgs_left.checked_sub(1)?;
        let source = source.trim_start_matches('\u{feff}');
        if source.len() > MAX_SVG_BYTES || self.pixels_left == 0 || self.encoded_left == 0 {
            return None;
        }
        let xml = Document::parse_with_options(
            source,
            ParsingOptions {
                nodes_limit: MAX_SVG_NODES,
                ..Default::default() // DTDs and external entities disabled
            },
        )
        .ok()?;
        let root = xml.root_element();
        if root.tag_name().name() != "svg"
            || xml.descendants().any(|node| {
                node.ancestors().take(MAX_SVG_DEPTH + 1).count() > MAX_SVG_DEPTH
                    || node.is_element()
                        && matches!(
                            node.tag_name().name(),
                            "filter"
                                | "pattern"
                                | "mask"
                                | "use"
                                | "foreignObject"
                                | "script"
                                | "animate"
                                | "animateMotion"
                                | "animateTransform"
                                | "set"
                        )
            })
        {
            return None;
        }
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_xmltree(&xml, &options).ok()?;
        if tree.root().children().is_empty() {
            return None;
        }
        let size = tree.size().to_int_size();
        let pixels = size.width().checked_mul(size.height())?;
        if size.width() > MAX_SIDE || size.height() > MAX_SIDE || pixels > MAX_SVG_PIXELS {
            return None;
        }
        self.pixels_left = self.pixels_left.checked_sub(pixels)?;
        let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height())?;
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png().ok()?;
        if png.len() > MAX_RENDERED_IMAGE_BYTES {
            return None;
        }
        self.charge(format!("data:image/png;base64,{}", STANDARD.encode(png)))
    }

    pub(super) fn mermaid(&mut self, source: &str, dark: bool) -> Option<String> {
        self.mermaids_left = self.mermaids_left.checked_sub(1)?;
        self.charge(agent_core::diagram::render_mermaid_image(
            super::super::DIAGRAM_PROGRAM,
            source,
            dark,
        )?)
    }

    fn charge(&mut self, image: String) -> Option<String> {
        self.encoded_left = self.encoded_left.checked_sub(image.len())?;
        Some(image)
    }
}
