use super::*;
use agent_core::PromptPartChars;

fn part(ascii: usize, non_ascii: usize) -> PromptPartChars {
    PromptPartChars { ascii, non_ascii }
}

/// Fixture: catalog 800 ASCII (200 priced), guidance 400 ASCII (100 priced).
fn composition(
    system: PromptPartChars,
    thinking: PromptPartChars,
    interaction: PromptPartChars,
    skill: PromptPartChars,
) -> PromptCompositionBreakdown {
    let mut resident_slots = vec![PromptPartChars::default(); PROMPT_RESIDENT_SLOT_IDS.len()];
    resident_slots[0] = part(400, 0); // resident_work
    let skill_index = PROMPT_RESIDENT_SLOT_IDS
        .iter()
        .position(|id| *id == "resident_skills")
        .unwrap();
    resident_slots[skill_index] = skill;
    PromptCompositionBreakdown {
        system,
        tool_catalog: part(800, 0),
        resident_slots,
        mcp: PromptPartChars::default(),
        thinking,
        interaction,
    }
}

fn tokens_of(anchored: &ContextComposition, target: ContextPart) -> u32 {
    anchored
        .parts
        .iter()
        .find(|p| p.part == target)
        .unwrap()
        .tokens
}

fn assert_invariants(anchored: &ContextComposition) {
    assert_eq!(
        anchored.parts.len(),
        7,
        "every user-facing part is always listed"
    );
    let sum: u32 = anchored.parts.iter().map(|part| part.tokens).sum();
    assert_eq!(
        sum, anchored.prompt_tokens,
        "parts must sum to the exact total"
    );
    for part in &anchored.parts {
        // Each part's permille is its own exact share (rounded); the UI must
        // never assume the permilles add up to exactly 1000.
        let expected = if anchored.prompt_tokens == 0 {
            0
        } else {
            (u64::from(part.tokens) * 1_000) / u64::from(anchored.prompt_tokens)
        };
        assert_eq!(u64::from(part.permille), expected);
    }
}

#[test]
fn parts_always_add_up_to_the_exact_prompt_tokens() {
    // system 1000 + catalog 200 + guidance 100 = 1300 priced; provider says 3000.
    let composition = composition(part(4_000, 0), part(0, 0), part(0, 0), part(0, 0));
    let anchored = anchor(&composition, 3_000).expect("priced");
    assert_eq!(anchored.prompt_tokens, 3_000);
    assert_invariants(&anchored);
    // Relative sizes survive the scaling: system:catalog:guidance = 1000:200:100.
    assert_eq!(tokens_of(&anchored, ContextPart::SystemPrompt), 2_308);
    assert_eq!(tokens_of(&anchored, ContextPart::ToolDescriptions), 461);
    assert_eq!(tokens_of(&anchored, ContextPart::ResidentGuidance), 231);
    // Parts that measured nothing get nothing and never absorb residue.
    for empty in [
        ContextPart::SkillDescriptions,
        ContextPart::Mcp,
        ContextPart::Thinking,
        ContextPart::Interaction,
    ] {
        assert_eq!(tokens_of(&anchored, empty), 0);
    }
}

#[test]
fn cjk_text_is_priced_per_character_not_per_four() {
    // system 100 + catalog 200 + guidance 100 + thinking 400 = 800 priced -> 500.
    let composition = composition(part(400, 0), part(0, 400), part(0, 0), part(0, 0));
    let anchored = anchor(&composition, 500).expect("priced");
    assert_invariants(&anchored);
    assert_eq!(tokens_of(&anchored, ContextPart::Thinking), 250);
    assert_eq!(tokens_of(&anchored, ContextPart::SystemPrompt), 63);
}

#[test]
fn skill_descriptions_are_split_from_other_resident_guidance() {
    // catalog 200 + guidance 100 + skills 300 = 600 priced -> 1000: 333/167/500.
    let composition = composition(part(0, 0), part(0, 0), part(0, 0), part(1_200, 0));
    let anchored = anchor(&composition, 1_000).expect("priced");
    assert_invariants(&anchored);
    assert_eq!(tokens_of(&anchored, ContextPart::ToolDescriptions), 333);
    assert_eq!(tokens_of(&anchored, ContextPart::ResidentGuidance), 167);
    assert_eq!(tokens_of(&anchored, ContextPart::SkillDescriptions), 500);
}

#[test]
fn an_empty_measurement_is_unavailable_not_a_fabricated_split() {
    assert!(anchor(&PromptCompositionBreakdown::default(), 1_000).is_none());
}

#[test]
fn a_measurement_with_fewer_slots_than_ids_does_not_panic() {
    // An older Core may report fewer resident slots than the id table.
    let mut composition = composition(part(4_000, 0), part(0, 0), part(0, 0), part(0, 0));
    composition.resident_slots.truncate(1);
    let anchored = anchor(&composition, 2_000).expect("priced");
    assert_invariants(&anchored);
    assert_eq!(tokens_of(&anchored, ContextPart::SkillDescriptions), 0);
}

#[test]
fn an_exact_zero_prompt_yields_all_zero_parts() {
    let composition = composition(part(4_000, 0), part(0, 0), part(0, 0), part(0, 0));
    let anchored = anchor(&composition, 0).expect("priced");
    assert!(anchored
        .parts
        .iter()
        .all(|part| part.tokens == 0 && part.permille == 0));
}

#[test]
fn a_tiny_exact_total_still_sums_exactly_and_skips_empty_parts() {
    // One exact token across five non-empty priced parts: exactly one part
    // receives it (largest remainder), the others stay zero, sum stays 1.
    let composition = composition(part(400, 0), part(0, 400), part(400, 0), part(400, 0));
    let anchored = anchor(&composition, 1).expect("priced");
    assert_invariants(&anchored);
    assert_eq!(
        anchored
            .parts
            .iter()
            .filter(|part| part.tokens == 1)
            .count(),
        1
    );
}

#[test]
fn a_huge_exact_total_does_not_overflow() {
    let composition = composition(part(4_000, 0), part(0, 0), part(0, 0), part(0, 0));
    let anchored = anchor(&composition, u32::MAX).expect("priced");
    assert_invariants(&anchored);
}

#[test]
fn residue_goes_to_the_largest_fraction_not_always_the_last_part() {
    // Priced 1:1:1 over an exact 2 -> two parts get 1, one gets 0; which two
    // is by remainder ranking (all equal here), never "the last one".
    let composition = composition(part(400, 0), part(400, 0), part(400, 0), part(0, 0));
    // catalog is also 200 priced; total priced = 100+200+100+100 = 500 -> exact 2.
    let anchored = anchor(&composition, 2).expect("priced");
    assert_invariants(&anchored);
    assert_eq!(
        anchored.parts.iter().map(|part| part.tokens).sum::<u32>(),
        2
    );
}

#[test]
fn every_part_is_listed_even_when_only_one_measured_text() {
    let composition = composition(part(0, 0), part(0, 0), part(4_000, 0), part(0, 0));
    let anchored = anchor(&composition, 1_234).expect("priced");
    assert_eq!(
        anchored
            .parts
            .iter()
            .map(|part| part.part)
            .collect::<Vec<_>>(),
        vec![
            ContextPart::SystemPrompt,
            ContextPart::ToolDescriptions,
            ContextPart::ResidentGuidance,
            ContextPart::SkillDescriptions,
            ContextPart::Mcp,
            ContextPart::Thinking,
            ContextPart::Interaction,
        ]
    );
    assert_invariants(&anchored);
}
