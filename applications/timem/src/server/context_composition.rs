//! Context composition projection for the WebUI.
//!
//! Core measures the prompt by part in characters (`PromptCompositionBreakdown`).
//! The provider reports one exact number per request: `usage.prompt_tokens`.
//! This module turns the measurement into user-facing token counts:
//!
//! * Every part is first priced by script: ASCII ~4 chars/token, CJK ~1
//!   char/token (the same rule Core uses for action output).
//! * The priced parts are then scaled so they add up to the exact
//!   `prompt_tokens`. Known text therefore keeps its relative size and the
//!   unknown remainder is shared proportionally — the parts always sum to the
//!   provider's total, never to an estimate of it.
//! * Resident slots are folded into the two user-facing groups: work guidance
//!   (instructions, work file, team, roles/scopes/restart/runtime) and
//!   user-toggleable Skill descriptions. Internal slot ids never reach the UI.
//!
//! This is a display-only estimate. The compaction threshold keeps reading the
//! exact total and never consumes anything produced here.

use agent_core::{PromptCompositionBreakdown, PromptPartChars, PROMPT_RESIDENT_SLOT_IDS};
use serde::Serialize;

/// User-facing parts of the context, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ContextPart {
    SystemPrompt,
    ToolDescriptions,
    ResidentGuidance,
    SkillDescriptions,
    Mcp,
    Thinking,
    Interaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct ContextPartTokens {
    pub part: ContextPart,
    /// Estimated tokens of this part inside the request's exact prompt.
    pub tokens: u32,
    /// Share of the exact prompt in thousandths (0..=1000), so the UI can show
    /// percentages without re-deriving them from rounded counts.
    pub permille: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ContextComposition {
    /// The provider's exact `prompt_tokens` the parts were anchored to.
    pub prompt_tokens: u32,
    pub parts: Vec<ContextPartTokens>,
}

/// Characters priced by script, in whole tokens.
fn priced(part: &PromptPartChars) -> u64 {
    (part.ascii as u64).div_ceil(4) + part.non_ascii as u64
}

fn sum(parts: &[PromptPartChars]) -> PromptPartChars {
    parts
        .iter()
        .fold(PromptPartChars::default(), |mut acc, part| {
            acc.ascii += part.ascii;
            acc.non_ascii += part.non_ascii;
            acc
        })
}

/// `resident_slots` index of the user-toggleable Skill descriptions.
const SKILL_SLOT: &str = "resident_skills";

/// Price the measured parts and scale them to `prompt_tokens`.
///
/// When the measurement is missing or prices to zero, `None` is returned and
/// the caller reports the composition as unavailable rather than inventing a
/// split.
pub(super) fn anchor(
    composition: &PromptCompositionBreakdown,
    prompt_tokens: u32,
) -> Option<ContextComposition> {
    // Slot lists may be shorter than the id table (older Core, partial
    // measurement); index defensively instead of panicking.
    let skill_index = PROMPT_RESIDENT_SLOT_IDS
        .iter()
        .position(|id| *id == SKILL_SLOT);
    let skill = skill_index
        .and_then(|index| composition.resident_slots.get(index).copied())
        .unwrap_or_default();
    let guidance = sum(&composition
        .resident_slots
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != skill_index)
        .map(|(_, slot)| *slot)
        .collect::<Vec<_>>());
    let priced_parts: [(ContextPart, u64); 7] = [
        (ContextPart::SystemPrompt, priced(&composition.system)),
        (
            ContextPart::ToolDescriptions,
            priced(&composition.tool_catalog),
        ),
        (ContextPart::ResidentGuidance, priced(&guidance)),
        (ContextPart::SkillDescriptions, priced(&skill)),
        (ContextPart::Mcp, priced(&composition.mcp)),
        (ContextPart::Thinking, priced(&composition.thinking)),
        (ContextPart::Interaction, priced(&composition.interaction)),
    ];
    let total_priced: u64 = priced_parts.iter().map(|(_, tokens)| *tokens).sum();
    if total_priced == 0 {
        return None;
    }
    // Largest-remainder rounding over u128 so `tokens * exact` cannot
    // overflow for any realistic prompt (u32 * u32 fits u64, but the
    // intermediate here also carries the priced totals).
    let exact = u128::from(prompt_tokens);
    let total = u128::from(total_priced);
    let mut scaled: Vec<(ContextPart, u128, u128)> = priced_parts
        .iter()
        .map(|(part, tokens)| {
            let numerator = u128::from(*tokens) * exact;
            // Floor share plus the fractional remainder (scaled by `total`
            // to stay integral) used to rank the leftover units.
            (*part, numerator / total, numerator % total)
        })
        .collect();
    let assigned: u128 = scaled.iter().map(|(_, floor, _)| *floor).sum();
    let mut leftover = exact.saturating_sub(assigned);
    // Hand the remaining units to the largest fractional remainders first;
    // ties fall to display order, which keeps the split stable across requests.
    let mut order: Vec<usize> = (0..scaled.len()).collect();
    order.sort_by(|&a, &b| scaled[b].2.cmp(&scaled[a].2).then(a.cmp(&b)));
    let mut index = 0;
    while leftover > 0 && !order.is_empty() {
        let target = order[index % order.len()];
        scaled[target].1 += 1;
        leftover -= 1;
        index += 1;
    }
    let parts = scaled
        .into_iter()
        .map(|(part, tokens, _)| {
            let tokens = tokens.min(u128::from(u32::MAX)) as u32;
            let permille = (u128::from(tokens) * 1_000).checked_div(exact).unwrap_or(0) as u32;
            ContextPartTokens {
                part,
                tokens,
                permille,
            }
        })
        .collect();
    Some(ContextComposition {
        prompt_tokens,
        parts,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/context_composition_tests.rs"]
mod tests;
