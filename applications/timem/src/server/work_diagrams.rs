//! Preserve published artifact IDs and direct diagrams in work order when
//! the event window is trimmed. No tool arguments, reasoning or preview text.
use agent_core::diagram;
use comrak::{nodes::NodeValue, parse_document, Arena, Options};
use serde::Serialize;
use serde_json::Value;

const MAX_DIAGRAMS: usize = 48;
const MAX_BYTES: usize = 128 * 1024;
const MAX_MARKDOWN_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct WorkDiagrams {
    items: Vec<Diagram>,
    truncated: bool,
    #[serde(skip)]
    bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
enum Diagram {
    Inline {
        language: &'static str,
        source: String,
    },
    Published {
        artifact_id: String,
    },
}

// This projection holds Markdown, never an SVG approval. Only the separate
// same-turn Core result may authorize the Web renderer to resolve a reference.
fn language(info: &str) -> Option<&'static str> {
    let label = info.split_ascii_whitespace().next()?;
    ["mermaid", "timem-svg"]
        .into_iter()
        .find(|name| label.eq_ignore_ascii_case(name))
}

impl WorkDiagrams {
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty() && !self.truncated
    }

    pub(super) fn observe(&mut self, source: &str, event: &Value) {
        if source != "core_topic" {
            return;
        }
        let body = &event["payload"];
        match event["topic"]["name"].as_str() {
            Some(diagram::PUBLISHED) => {
                if let Some(id) = body["id"].as_str().filter(|id| diagram::valid_id(id)) {
                    // Each explicit publish is a new occurrence, even for the same ID.
                    if self.items.len() < MAX_DIAGRAMS {
                        self.items.push(Diagram::Published {
                            artifact_id: id.to_owned(),
                        });
                    } else {
                        self.truncated = true;
                    }
                }
            }
            _ if self.items.len() >= MAX_DIAGRAMS && self.truncated => {}
            Some(super::CORE_TOPIC_MODEL_RESPONSE) => {
                for field in ["free_talk", "progress"] {
                    if let Some(text) = body[field].as_str() {
                        self.collect(text);
                    }
                }
            }
            Some(agent_core::CORE_TOPIC_MEMO) if body["op"] == "stops_finish" => {
                if let Some(text) = body["summary"].as_str() {
                    self.collect(text);
                }
            }
            _ => {}
        }
    }

    fn collect(&mut self, text: &str) {
        if !(text.contains("```") || text.contains("~~~")) {
            return;
        }
        let candidate = text.lines().any(|line| {
            line.split_once("```")
                .or_else(|| line.split_once("~~~"))
                .is_some_and(|(_, info)| language(info.trim_start_matches(['`', '~'])).is_some())
        });
        if !candidate {
            return;
        }
        if text.len() > MAX_MARKDOWN_BYTES {
            self.truncated = true;
            return;
        }
        // A regex alone also picks up examples inside longer code fences and
        // an interrupted last block. Use CommonMark's explicit closure bit.
        let arena = Arena::new();
        let root = parse_document(&arena, text, &Options::default());
        for node in root.descendants() {
            let data = node.data.borrow();
            let NodeValue::CodeBlock(block) = &data.value else {
                continue;
            };
            if !block.fenced || !block.closed {
                continue;
            }
            let Some(language) = language(&block.info) else {
                continue;
            };
            let source = block.literal.strip_suffix('\n').unwrap_or(&block.literal);
            if source.trim().is_empty()
                || self
                    .items
                    .iter()
                    .any(|item| matches!(item, Diagram::Inline {language: lang, source: text} if *lang==language && text==source))
            {
                continue;
            }
            if self.items.len() >= MAX_DIAGRAMS {
                self.truncated = true;
                return;
            }
            if self.bytes + source.len() > MAX_BYTES {
                self.truncated = true;
                continue;
            }
            self.bytes += source.len();
            self.items.push(Diagram::Inline {
                language,
                source: source.to_owned(),
            });
        }
    }
}
