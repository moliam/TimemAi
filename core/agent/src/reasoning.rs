//! Protocol-independent reasoning policy. No wire-field names belong here.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReasoningPreference {
    Unspecified,
    Disabled,
    Enabled { intensity: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningDemand {
    Ordinary,
    Required,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectiveReasoning {
    Unspecified,
    Disabled,
    Enabled { intensity: Option<String> },
}

impl EffectiveReasoning {
    /// Wire-facing label used by change projections; empty for an unknown
    /// policy so a projection never invents a level name.
    pub fn intensity_label(&self) -> &str {
        match self {
            Self::Disabled => "none",
            Self::Enabled { intensity } => intensity.as_deref().unwrap_or(""),
            Self::Unspecified => "",
        }
    }
}

impl ReasoningPreference {
    /// Compatibility boundary for existing persisted settings. Either explicit
    /// disable wins; an intensity alone is an opt-in. Unknown provider levels
    /// remain intact for upstream validation, never silently downgraded.
    pub fn from_legacy(enabled: Option<bool>, intensity: Option<&str>) -> Self {
        if enabled == Some(false) || matches!(intensity, Some("disabled" | "none")) {
            Self::Disabled
        } else if enabled == Some(true) || intensity.is_some() {
            Self::Enabled {
                intensity: intensity.map(str::to_owned),
            }
        } else {
            Self::Unspecified
        }
    }

    pub fn resolve(&self, demand: ReasoningDemand) -> EffectiveReasoning {
        match self {
            Self::Unspecified => EffectiveReasoning::Unspecified,
            Self::Disabled => EffectiveReasoning::Disabled,
            Self::Enabled { .. } if demand == ReasoningDemand::Ordinary => {
                EffectiveReasoning::Disabled
            }
            Self::Enabled { intensity } => EffectiveReasoning::Enabled {
                intensity: intensity.clone(),
            },
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/reasoning_tests.rs"]
mod tests;

/// Hard bounds for the model-requested offset relative to H0. The effective
/// level is clamped again inside the declared ordered subset, so these only
/// keep the counter itself bounded across a turn.
pub const REASONING_ADJUST_MIN: i32 = -8;
pub const REASONING_ADJUST_MAX: i32 = 8;
/// Model-initiated adjustments per turn. Every call costs one model round
/// trip; a flip-flopping model must not spend the turn on this tool.
pub const MAX_REASONING_ADJUSTMENTS_PER_TURN: u8 = 4;

fn is_disabled_level(level: &str) -> bool {
    matches!(level, "none" | "disabled")
}

fn enabled(level: &str) -> EffectiveReasoning {
    EffectiveReasoning::Enabled {
        intensity: Some(level.to_owned()),
    }
}

/// One model-requested step of the `reason_effort` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningAdjustDirection {
    Boost,
    Decrease,
}

/// What the tool did. The model is told which end of the range it is at
/// when the step changed nothing; actual level names and the size of the
/// range are deliberately not part of this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningAdjustOutcome {
    Applied,
    /// The step changed nothing because the effective level already sits at
    /// `at_high` (top) or `!at_high` (bottom) of the declared range.
    AtLimit {
        at_high: bool,
    },
}

impl ReasoningAdjustOutcome {
    /// Exact text the tool returns to the model as `status`.
    pub fn status_text(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::AtLimit { at_high: true } => "cannot boost, already at high limit",
            Self::AtLimit { at_high: false } => "cannot decrease, already at low limit",
        }
    }
}

/// `levels` is the ordered non-disabled subset of the active endpoint and
/// `anchor` the index of the daily level inside it. The effective level at
/// `adjust` steps from the daily level is `levels[anchor + adjust]`, clamped
/// to both ends. This is the same arithmetic `resolve_daily` performs, used
/// by the `reason_effort` tool only to answer `applied` versus `at_limit`.
pub fn shifted_level(levels: &[String], anchor: usize, adjust: i32) -> Option<String> {
    if levels.is_empty() {
        return None;
    }
    let index = (anchor as i64 + adjust as i64).clamp(0, levels.len() as i64 - 1) as usize;
    Some(levels[index].clone())
}

/// Position of `level` among the non-disabled ordered levels.
fn step_position(ordered: &[String], level: &str) -> Option<usize> {
    ordered
        .iter()
        .filter(|v| !is_disabled_level(v))
        .position(|v| v == level)
}

/// `level` moved by `adjust` steps inside the non-disabled ordered levels,
/// clamped to both ends. `None` when the ordering does not declare `level`.
fn shift_level(ordered: &[String], level: &str, adjust: i32) -> Option<String> {
    let position = step_position(ordered, level)?;
    let steps: Vec<&String> = ordered.iter().filter(|v| !is_disabled_level(v)).collect();
    let index = (position as i64 + adjust as i64).clamp(0, steps.len() as i64 - 1) as usize;
    Some(steps[index].clone())
}

/// H0 always applies, moved by the model-requested `adjust` within the
/// model-ordered non-disabled levels. H1 selects the second-highest declared
/// eligible level on critical calls, never downgrades below H0 + adjust, and
/// cannot invent an ordering when capabilities are unknown.
pub fn resolve_daily(
    daily: Option<&str>,
    explicitly_enabled: bool,
    adaptive: Option<bool>,
    ordered: &[String],
    critical: bool,
    adjust: i32,
) -> EffectiveReasoning {
    let disabled = matches!(daily, Some("none" | "disabled"));
    let baseline = if disabled {
        EffectiveReasoning::Disabled
    } else if daily.is_some() || explicitly_enabled {
        EffectiveReasoning::Enabled {
            intensity: daily.map(str::to_owned),
        }
    } else {
        EffectiveReasoning::Unspecified
    };
    // A model-requested offset only moves a declared, enabled daily level;
    // disabled or unknown daily levels keep the baseline and only H1 applies.
    let daily_level = daily.filter(|level| !disabled && !level.is_empty());
    let start = daily_level.and_then(|level| ordered.iter().position(|v| v == level));
    let baseline = match (adjust, start) {
        (0, _) | (_, None) => baseline,
        (_, Some(_)) => match shift_level(ordered, daily_level.unwrap_or_default(), adjust) {
            Some(level) => enabled(&level),
            None => baseline,
        },
    };
    if !critical || !adaptive.unwrap_or(!disabled && (daily.is_some() || explicitly_enabled)) {
        return baseline;
    }
    let eligible: Vec<_> = ordered
        .iter()
        .skip(start.unwrap_or(0))
        .filter(|v| !is_disabled_level(v))
        .collect();
    if eligible.is_empty() {
        return baseline;
    }
    let h1 = eligible[eligible.len().saturating_sub(2)];
    let EffectiveReasoning::Enabled {
        intensity: Some(current),
    } = &baseline
    else {
        return enabled(h1);
    };
    match (step_position(ordered, current), step_position(ordered, h1)) {
        (Some(a), Some(b)) if a > b => baseline,
        _ => enabled(h1),
    }
}
