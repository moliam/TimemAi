use super::*;

#[test]
fn policy_is_protocol_independent_and_disable_wins() {
    for enabled in [None, Some(false), Some(true)] {
        for intensity in [
            None,
            Some("disabled"),
            Some("none"),
            Some("high"),
            Some("provider-level"),
        ] {
            let preference = ReasoningPreference::from_legacy(enabled, intensity);
            for demand in [ReasoningDemand::Ordinary, ReasoningDemand::Required] {
                let expected =
                    if enabled == Some(false) || matches!(intensity, Some("disabled" | "none")) {
                        EffectiveReasoning::Disabled
                    } else if enabled.is_none() && intensity.is_none() {
                        EffectiveReasoning::Unspecified
                    } else if demand == ReasoningDemand::Ordinary {
                        EffectiveReasoning::Disabled
                    } else {
                        EffectiveReasoning::Enabled {
                            intensity: intensity.map(str::to_owned),
                        }
                    };
                assert_eq!(preference.resolve(demand), expected);
            }
        }
    }
}

#[test]
fn daily_policy_boosts_only_with_declared_eligible_capabilities() {
    let ordered: Vec<String> = ["none", "low", "medium", "high", "max"]
        .map(str::to_owned)
        .to_vec();
    let enabled = |s: &str| EffectiveReasoning::Enabled {
        intensity: Some(s.into()),
    };
    for (daily, adaptive, critical, expected) in [
        ("low", None, false, enabled("low")),
        ("low", None, true, enabled("high")),
        ("low", Some(false), true, enabled("low")),
        ("max", Some(true), true, enabled("max")),
        ("none", None, true, EffectiveReasoning::Disabled),
        ("none", Some(true), true, enabled("high")),
    ] {
        assert_eq!(
            resolve_daily(Some(daily), false, adaptive, &ordered, critical, 0),
            expected
        );
    }
    assert_eq!(
        resolve_daily(Some("low"), false, Some(true), &[], true, 0),
        enabled("low")
    );
    assert_eq!(
        resolve_daily(Some("none"), false, Some(true), &["none".into()], true, 0),
        EffectiveReasoning::Disabled
    );
    assert_eq!(
        resolve_daily(Some("none"), false, Some(true), &["high".into()], true, 0),
        enabled("high")
    );
}

#[test]
fn model_requested_offset_moves_within_declared_levels_and_clamps() {
    let ordered: Vec<String> = ["none", "low", "medium", "high", "max"]
        .map(str::to_owned)
        .to_vec();
    let enabled = |s: &str| EffectiveReasoning::Enabled {
        intensity: Some(s.into()),
    };
    let resolve = |critical: bool, adjust: i32| {
        resolve_daily(
            Some("medium"),
            false,
            Some(true),
            &ordered,
            critical,
            adjust,
        )
    };
    // Ordinary requests follow H0 + adjust, never below the lowest or above
    // the highest declared level; "none" is never reached by stepping down.
    for (adjust, expected) in [
        (0, "medium"),
        (1, "high"),
        (2, "max"),
        (3, "max"),
        (-1, "low"),
        (-2, "low"),
        (-8, "low"),
    ] {
        assert_eq!(resolve(false, adjust), enabled(expected), "adjust={adjust}");
    }
    // Critical calls never drop below H1 even when the model asked to
    // decrease, and a boosted H0 + adjust above H1 is kept rather than pulled
    // back. H1 for medium in this ordering is "high" (second-highest).
    assert_eq!(resolve(true, -2), enabled("high"));
    assert_eq!(resolve(true, 0), enabled("high"));
    assert_eq!(resolve(true, 1), enabled("high"));
    assert_eq!(resolve(true, 2), enabled("max"));
    assert_eq!(resolve(true, 3), enabled("max"));
    let ordered5: Vec<String> = ["low", "medium", "high", "xhigh", "max"]
        .map(str::to_owned)
        .to_vec();
    let resolve5 = |critical: bool, adjust: i32| {
        resolve_daily(
            Some("medium"),
            false,
            Some(true),
            &ordered5,
            critical,
            adjust,
        )
    };
    assert_eq!(resolve5(false, 0), enabled("medium"));
    assert_eq!(resolve5(false, 2), enabled("xhigh"));
    assert_eq!(resolve5(true, 0), enabled("xhigh"));
    assert_eq!(resolve5(true, -1), enabled("xhigh"));
    assert_eq!(resolve5(true, 3), enabled("max"));
    let resolve_low = |critical: bool, adjust: i32| {
        resolve_daily(Some("low"), false, Some(true), &ordered, critical, adjust)
    };
    assert_eq!(resolve_low(true, 0), enabled("high"));
    assert_eq!(resolve_low(true, -1), enabled("high"));
    assert_eq!(resolve_low(false, 1), enabled("medium"));
    // An undeclared daily level ignores the offset entirely (fail closed).
    assert_eq!(
        resolve_daily(Some("ultra"), false, Some(true), &ordered, false, 2),
        enabled("ultra")
    );
    // Disabled reasoning is never revived by an offset.
    assert_eq!(
        resolve_daily(Some("none"), false, Some(true), &ordered, false, 1),
        EffectiveReasoning::Disabled
    );
}
