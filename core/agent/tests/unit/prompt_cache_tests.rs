use super::*;

#[test]
fn cache_planner_splits_xml_static_prompt_boundary_from_xml_deltas() {
    let prompt = "<Timem System Prompt>\nSTATIC XML\n</Timem System Prompt>\n<prompt_delta id=\"pd_1\" time_ms=\"1\">\n<USER>\ndelta1\n</USER>\n</prompt_delta>\n<prompt_delta id=\"pd_2\" time_ms=\"2\">\n<RUNTIME>\ndelta2\n</RUNTIME>\n</prompt_delta>";

    let (static_prompt, dynamic_prompt) = split_prompt(prompt);
    assert_eq!(static_prompt, "STATIC XML");
    assert!(dynamic_prompt.starts_with("<prompt_delta id=\"pd_1\""));
    assert!(!dynamic_prompt.contains("<Timem System Prompt>"));

    let parts = prompt_parts_from_rendered_prompt(prompt);
    assert_eq!(parts.static_prompt, "STATIC XML");
    assert!(parts.old_deltas.contains("pd_1"));
    assert!(parts.new_delta.contains("pd_2"));

    let blocks = plan_prompt_cache(prompt);
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].role, PromptBlockRole::System);
    assert_eq!(blocks[0].text, "STATIC XML");
    assert!(blocks[1].text.contains("pd_1"));
    assert!(blocks[2].text.contains("pd_2"));
}

#[test]
fn cache_planner_does_not_treat_dynamic_tool_output_as_static_prompt() {
    let prompt = r#"<prompt_delta id="pd_31" time_ms="1">

## RUNTIME
core/agent/tests/unit/prompt_render_tests.rs:86: assert!(rendered.starts_with("<Timem System Prompt>\n"));
core/agent/tests/unit/prompt_render_tests.rs:89: assert!(rendered.ends_with("\n</Timem System Prompt>"));

</prompt_delta>"#;

    let (static_prompt, dynamic_prompt) = split_prompt(prompt);
    assert!(static_prompt.is_empty());
    assert_eq!(dynamic_prompt, prompt);

    let parts = prompt_parts_from_rendered_prompt(prompt);
    assert_eq!(parts.static_prompt, prompt);
    assert_ne!(
        parts.static_prompt,
        "\"));\ncore/agent/tests/unit/prompt_render_tests.rs:89: assert!(rendered.ends_with(\"\n"
    );
}

#[test]
fn cache_planner_keeps_outer_static_boundary_when_dynamic_output_repeats_markers() {
    let prompt = r#"<Timem System Prompt>
STATIC XML
</Timem System Prompt>
<prompt_delta id="pd_31" time_ms="1">

## RUNTIME
assert!(rendered.starts_with("<Timem System Prompt>\n"));
assert!(rendered.ends_with("\n</Timem System Prompt>"));

</prompt_delta>"#;

    let (static_prompt, dynamic_prompt) = split_prompt(prompt);
    assert_eq!(static_prompt, "STATIC XML");
    assert!(dynamic_prompt.starts_with("<prompt_delta id=\"pd_31\""));
    assert!(dynamic_prompt.contains("<Timem System Prompt>"));
    assert!(dynamic_prompt.contains("</Timem System Prompt>"));
}

#[test]
fn cache_planner_supports_xml_style_prompt_delta_boundaries() {
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n<prompt_delta id=\"pd_1\" time_ms=\"1\">\n<USER>\ndelta1\n</USER>\n</prompt_delta>\n<prompt_delta id=\"pd_2\" time_ms=\"2\">\n<USER>\ndelta2\n</USER>\n</prompt_delta>";

    let parts = prompt_parts_from_rendered_prompt(prompt);
    assert!(parts.old_deltas.contains("pd_1"));
    assert!(parts.new_delta.contains("pd_2"));

    let blocks = plan_prompt_cache(prompt);
    assert_eq!(blocks.len(), 3);
    assert!(blocks[1].text.contains("pd_1"));
    assert!(blocks[2].text.contains("pd_2"));
}

#[test]
fn cache_planner_splits_static_and_dynamic_prompt() {
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\ndelta1\n[END DELTA]";

    let blocks = plan_prompt_cache(prompt);

    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].role, PromptBlockRole::System);
    assert_eq!(blocks[0].text, "STATIC");
    assert_eq!(blocks[0].cache, CacheControl::Ephemeral);
    assert_eq!(blocks[1].role, PromptBlockRole::User);
    assert!(blocks[1].text.contains("delta1"));
    assert_eq!(blocks[1].cache, CacheControl::Ephemeral);
}

#[test]
fn cache_planner_marks_only_recent_dynamic_tail() {
    let mut prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
    for idx in 1..=5 {
        prompt.push_str(&format!(
            "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## ASSISTANT\ndelta {idx}\n[END DELTA]\n"
        ));
    }

    let blocks = plan_prompt_cache(&prompt);
    let cached_texts = blocks
        .iter()
        .filter(|block| block.cache == CacheControl::Ephemeral)
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>();

    assert!(cached_texts.contains(&"STATIC"));
    assert!(!cached_texts.iter().any(|text| text.contains("delta 2")));
    assert!(cached_texts.iter().any(|text| text.contains("delta 3")));
    assert!(cached_texts.iter().any(|text| text.contains("delta 4")));
    assert!(cached_texts.iter().any(|text| text.contains("delta 5")));
}

#[test]
fn cache_planner_keeps_one_delta_as_one_addressable_block() {
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nslice one\n\n## RUNTIME\nslice two\n[END DELTA]";

    let blocks = plan_prompt_cache(prompt);

    assert_eq!(blocks.len(), 2);
    assert!(blocks[1].text.contains("slice one"));
    assert!(blocks[1].text.contains("slice two"));
}

#[test]
fn formatted_response_trailer_is_not_cached_or_merged_into_delta() {
    let prompt = format!(
            "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\ndelta1\n[END DELTA]\n\n{}",
crate::prompt_render::formatted_response_trailer()
        );

    let parts = prompt_parts_from_rendered_prompt(&prompt);
    assert!(parts.new_delta.contains("delta1"));
    assert!(!parts
        .new_delta
        .contains("Please continue the work and respond as protocol requires"));

    let blocks = plan_prompt_cache(&prompt);
    assert_eq!(blocks.len(), 3);
    assert!(blocks[1].text.contains("delta1"));
    assert!(!blocks[1]
        .text
        .contains("Please continue the work and respond as protocol requires"));
    assert_eq!(blocks[1].cache, CacheControl::Ephemeral);
    assert_eq!(
        blocks[2].text,
        "Continue the work and follow the language guidance in the system prompt. Respond as the protocol requires:"
    );
    assert_eq!(blocks[2].cache, CacheControl::None);
}

#[test]
fn higher_reasoning_intensity_trailer_is_an_uncached_final_block() {
    let prompt = format!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\ndelta1\n[END DELTA]\n\n{}",
        crate::prompt_render::REASONING_INTENSITY_UPGRADE_TRAILER,
    );

    let blocks = plan_prompt_cache(&prompt);
    assert_eq!(
        blocks.last().unwrap().text,
        crate::prompt_render::REASONING_INTENSITY_UPGRADE_TRAILER
    );
    assert_eq!(blocks.last().unwrap().cache, CacheControl::None);
    assert!(!blocks[blocks.len() - 2]
        .text
        .contains("stronger reasoning than the normal H0 baseline"));
}

#[test]
fn temporary_repair_delta_is_not_cache_controlled() {
    let prompt = format!(
            "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nnormal delta\n[END DELTA]\n[BEGIN DELTA]\ndelta_id: temp_repair_123_1\n\n## ASSISTANT\nwrong\n\n## RUNTIME\nrepair\n[END DELTA]\n\n{}",
crate::prompt_render::formatted_response_trailer()
        );

    let blocks = plan_prompt_cache(&prompt);
    let repair_block = blocks
        .iter()
        .find(|block| block.text.contains("temp_repair_123_1"))
        .expect("missing temporary repair block");

    assert_eq!(repair_block.cache, CacheControl::None);
}

#[derive(Debug, Default)]
struct SimulatedCloudCache {
    stored_hashes: std::collections::HashSet<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct SimulatedCacheUsage {
    read_chars: usize,
    created_chars: usize,
}

impl SimulatedCloudCache {
    fn observe(&mut self, blocks: &[PromptBlock]) -> SimulatedCacheUsage {
        let mut prefix = String::new();
        let mut prefixes = Vec::new();
        let mut cache_indexes = Vec::new();
        for (idx, block) in blocks.iter().enumerate() {
            prefix.push_str(match block.role {
                PromptBlockRole::System => "\n<system>\n",
                PromptBlockRole::User => "\n<user>\n",
            });
            prefix.push_str(&block.text);
            prefixes.push((stable_text_fingerprint(&prefix), prefix.chars().count()));
            if block.cache == CacheControl::Ephemeral {
                cache_indexes.push(idx);
            }
        }

        let mut usage = SimulatedCacheUsage::default();
        let mut write_end = 0;
        for idx in cache_indexes.iter().copied() {
            let lookback_start = idx.saturating_sub(19);
            let mut best_hit = 0;
            for probe_idx in (lookback_start..=idx).rev() {
                let (hash, prefix_chars) = &prefixes[probe_idx];
                if self.stored_hashes.contains(hash) {
                    best_hit = *prefix_chars;
                    break;
                }
            }
            usage.read_chars = usage.read_chars.max(best_hit);
            let (hash, prefix_chars) = &prefixes[idx];
            if !self.stored_hashes.contains(hash) {
                write_end = write_end.max(*prefix_chars);
            }
        }
        usage.created_chars = write_end.saturating_sub(usage.read_chars);
        for idx in cache_indexes {
            self.stored_hashes.insert(prefixes[idx].0.clone());
        }
        usage
    }
}

fn rendered_prompt_with_stable_assistant_count(stable_count: usize) -> String {
    let mut prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
    for idx in 1..=stable_count {
        prompt.push_str(&format!(
                "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## ASSISTANT\nassistant stable checkpoint payload {idx}\n[END DELTA]\n"
            ));
    }
    let current = stable_count + 1;
    prompt.push_str(&format!(
            "[BEGIN DELTA]\ndelta_id: pd_{current}\n\n## USER\ncurrent user turn {current}\n[END DELTA]"
        ));
    prompt
}

#[test]
fn cache_planner_improves_hits_against_simulated_cloud_cache() {
    let mut cloud = SimulatedCloudCache::default();
    let usage1 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(1),
    ));
    let usage2 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(2),
    ));
    let usage3 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(3),
    ));
    let usage4 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(4),
    ));
    let usage5 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(5),
    ));
    let usage6 = cloud.observe(&plan_prompt_cache(
        &rendered_prompt_with_stable_assistant_count(6),
    ));

    assert!(usage1.created_chars > 0);
    assert_eq!(usage1.read_chars, 0);
    assert!(usage2.read_chars > 0, "static + recent tail should hit");
    assert!(usage2.created_chars > 0, "new tail block should be written");
    assert!(usage3.read_chars > 0, "previous tail prefix should hit");
    assert!(usage3.created_chars > 0, "new tail block should advance");
    assert!(usage4.read_chars > usage4.created_chars);
    assert!(
        usage5.created_chars > 0,
        "next turn should create the advanced tail block"
    );
    assert!(usage6.read_chars > usage6.created_chars);
}

#[test]
fn growing_old_delta_block_would_keep_cache_hits_low() {
    let mut cloud = SimulatedCloudCache::default();
    let mut created = Vec::new();
    let mut reads = Vec::new();
    for stable_count in 1..=4 {
        let parts = prompt_parts_from_rendered_prompt(
            &rendered_prompt_with_stable_assistant_count(stable_count),
        );
        let legacy_blocks = vec![
            PromptBlock {
                role: PromptBlockRole::System,
                text: parts.static_prompt,
                cache: CacheControl::Ephemeral,
            },
            PromptBlock {
                role: PromptBlockRole::User,
                text: parts.old_deltas,
                cache: CacheControl::Ephemeral,
            },
            PromptBlock {
                role: PromptBlockRole::User,
                text: parts.new_delta,
                cache: CacheControl::None,
            },
        ];
        let usage = cloud.observe(&legacy_blocks);
        created.push(usage.created_chars);
        reads.push(usage.read_chars);
    }

    assert!(
        created.iter().skip(1).all(|chars| *chars > 0),
        "legacy old_deltas block changes every turn and keeps creating cache"
    );
    assert!(
        reads.iter().skip(1).all(|chars| *chars < created[0] * 2),
        "legacy strategy mostly reuses only the small static block"
    );
}

#[test]
fn appending_delta_preserves_existing_cache_block_text_and_order() {
    fn rendered(delta_count: usize) -> String {
        let mut prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
        for idx in 1..=delta_count {
            prompt.push_str(&format!(
                "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## USER\nstable delta {idx}\n[END DELTA]\n"
            ));
        }
        prompt.push('\n');
        prompt.push_str(crate::prompt_render::RESPONSE_TRAILER);
        prompt
    }

    let before = plan_prompt_cache(&rendered(5));
    let after = plan_prompt_cache(&rendered(6));

    let before_without_trailer = &before[..before.len() - 1];
    let after_without_new_delta_and_trailer = &after[..before_without_trailer.len()];

    assert_eq!(
        before_without_trailer.len(),
        after_without_new_delta_and_trailer.len()
    );
    for (old, new) in before_without_trailer
        .iter()
        .zip(after_without_new_delta_and_trailer)
    {
        assert_eq!(old.role, new.role);
        assert_eq!(
            old.text, new.text,
            "cache-control eligibility may slide, but existing model-visible text must not change"
        );
    }

    assert!(after[after.len() - 2].text.contains("pd_6"));
    assert_eq!(before.last().unwrap().text, RESPONSE_TRAILER);
    assert_eq!(after.last().unwrap().text, RESPONSE_TRAILER);
    assert_eq!(before.last().unwrap().cache, CacheControl::None);
    assert_eq!(after.last().unwrap().cache, CacheControl::None);
}

#[test]
fn appending_delta_keeps_model_visible_token_text_as_a_prefix_before_trailer() {
    fn rendered(delta_count: usize) -> String {
        let mut prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
        for idx in 1..=delta_count {
            prompt.push_str(&format!(
                "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## USER\nstable delta {idx}\n[END DELTA]\n"
            ));
        }
        prompt.push('\n');
        prompt.push_str(crate::prompt_render::RESPONSE_TRAILER);
        prompt
    }

    fn visible_text_without_trailer(blocks: &[PromptBlock]) -> String {
        blocks
            .iter()
            .filter(|block| block.text != RESPONSE_TRAILER)
            .map(|block| {
                let role = match block.role {
                    PromptBlockRole::System => "<system>",
                    PromptBlockRole::User => "<user>",
                };
                format!("{role}\n{}", block.text)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    let before = visible_text_without_trailer(&plan_prompt_cache(&rendered(5)));
    let after = visible_text_without_trailer(&plan_prompt_cache(&rendered(6)));

    assert!(
        after.starts_with(&before),
        "appending a delta must preserve the exact prior model-visible token prefix"
    );
}

#[test]
fn quoted_resident_markers_in_a_checkpoint_never_start_new_cache_blocks() {
    for boundaries in crate::response_protocol::KNOWN_PROMPT_BOUNDARIES {
        let slot = boundaries.render_delta_open("resident_skills", 0);
        let next = boundaries.render_delta_open("resident_work_file", 0);
        let history = boundaries.render_delta_open("pd_8", 0);
        let later = boundaries.render_delta_open("pd_9", 0);
        let prompt = format!("{}\n{slot}real-index\n{next}work-file\n{history}checkpoint quotes:\n{slot}quoted-index\n{next}quoted-path\n{later}new input", boundaries.wrap_static_prompt("static"));
        let blocks = plan_prompt_cache(&prompt);
        assert_eq!(blocks.len(), 5);
        assert!(blocks[1].text.contains("real-index"));
        assert!(blocks[3].text.contains("quoted-index") && blocks[3].text.contains("quoted-path"));
        assert!(blocks[4].text.contains("new input"));
    }
}
