//! External access settings of a Session: the single-binding fields every
//! Host knows, the multi-binding list, and the structural bounds a corrupt or
//! hostile record must not escape.
use crate::session_store::{ExternalAccessSettings, FeishuBinding, FeishuScope};

fn binding(profile: &str, app_id: &str) -> FeishuBinding {
    FeishuBinding {
        profile: profile.to_owned(),
        app_id: Some(app_id.to_owned()),
        scope: Default::default(),
        group_name: None,
    }
}

fn settings_json() -> serde_json::Value {
    serde_json::to_value(ExternalAccessSettings {
        general_enabled: Some(true),
        ..ExternalAccessSettings::from_feishu_bindings([
            binding("team-a", "cli_a"),
            binding("team-b", "cli_b"),
        ])
        .unwrap()
    })
    .unwrap()
}

#[test]
fn single_binding_data_stays_in_the_legacy_shape() {
    let settings =
        ExternalAccessSettings::from_feishu_bindings([binding("team-a", "cli_a")]).unwrap();
    let json = serde_json::to_value(&settings).unwrap();
    assert_eq!(json["feishu_profile"], "team-a");
    assert_eq!(json["feishu_app_id"], "cli_a");
    assert!(
        json.get("feishu_bindings").is_none(),
        "a single binding serializes exactly as before: {json}"
    );
    assert_eq!(settings.feishu_bindings(), vec![binding("team-a", "cli_a")]);
}

#[test]
fn legacy_records_read_as_one_binding_and_round_trip_unchanged() {
    // What every earlier Host wrote: the two single fields, nothing else.
    let legacy = serde_json::json!({
        "general_enabled": null,
        "feishu_profile": "team-a",
        "feishu_app_id": "cli_a"
    });
    let settings: ExternalAccessSettings = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(settings.feishu_bindings(), vec![binding("team-a", "cli_a")]);
    assert_eq!(settings.feishu_binding_count(), 1);
    assert_eq!(
        settings.feishu_binding("team-a"),
        Some(binding("team-a", "cli_a"))
    );
    assert_eq!(
        serde_json::to_value(&settings).unwrap(),
        legacy,
        "no rewrite on load"
    );
}

#[test]
fn multi_binding_data_keeps_the_first_in_the_legacy_fields() {
    let json = settings_json();
    assert_eq!(
        json["feishu_profile"], "team-a",
        "an older Host still sees the first binding"
    );
    assert_eq!(json["feishu_app_id"], "cli_a");
    assert_eq!(json["feishu_bindings"].as_array().unwrap().len(), 1);
    let settings: ExternalAccessSettings = serde_json::from_value(json).unwrap();
    assert_eq!(
        settings.feishu_bindings(),
        vec![binding("team-a", "cli_a"), binding("team-b", "cli_b")]
    );
    assert_eq!(
        settings.feishu_binding("team-b"),
        Some(binding("team-b", "cli_b"))
    );
    assert_eq!(settings.feishu_binding_count(), 2);
}

#[test]
fn an_older_host_that_drops_the_list_loses_only_the_extra_bindings_on_rewrite() {
    // Model what an old binary does: unknown fields are ignored, then the
    // object is re-serialized from what it understood. This is the documented
    // downgrade boundary; the new Host refuses the matching legacy PUT.
    let mut json = settings_json();
    json.as_object_mut().unwrap().remove("feishu_bindings");
    let downgraded: ExternalAccessSettings = serde_json::from_value(json).unwrap();
    assert_eq!(
        downgraded.feishu_bindings(),
        vec![binding("team-a", "cli_a")]
    );
}

#[test]
fn duplicates_invalid_names_and_oversized_lists_are_refused_not_normalized() {
    assert_eq!(
        ExternalAccessSettings::from_feishu_bindings([
            binding("team-a", "cli_a"),
            binding("team-a", "cli_x")
        ])
        .unwrap_err(),
        "feishu_duplicate_binding"
    );
    for bad in ["", " team-a", "team-a ", "team\na"] {
        assert_eq!(
            ExternalAccessSettings::from_feishu_bindings([binding(bad, "cli_a")]).unwrap_err(),
            "feishu_profile_invalid",
            "{bad:?}"
        );
    }
    let long = "x".repeat(129);
    assert_eq!(
        ExternalAccessSettings::from_feishu_bindings([binding(&long, "cli_a")]).unwrap_err(),
        "feishu_profile_invalid"
    );
    // Every entry is well-formed yet the whole exceeds the byte budget.
    let many = (0..600).map(|i| binding(&format!("team-{i:04}"), &format!("cli_{i:04}")));
    assert_eq!(
        ExternalAccessSettings::from_feishu_bindings(many).unwrap_err(),
        "feishu_bindings_limit"
    );
    // Corrupt stored data (duplicate across the two shapes) collapses to the
    // first occurrence so a profile never maps to two gateways.
    let corrupt = ExternalAccessSettings {
        general_enabled: None,
        feishu_profile: Some("team-a".into()),
        feishu_app_id: Some("cli_a".into()),
        feishu_bindings: vec![binding("team-a", "cli_other"), binding("team-b", "cli_b")],
        ..Default::default()
    };
    assert_eq!(
        corrupt.feishu_bindings(),
        vec![binding("team-a", "cli_a"), binding("team-b", "cli_b")]
    );
    assert!(corrupt.feishu_bindings_bytes().is_some());
}

#[test]
fn clearing_the_list_clears_the_legacy_fields_too() {
    let settings = ExternalAccessSettings::from_feishu_bindings(Vec::new()).unwrap();
    assert_eq!(settings, ExternalAccessSettings::default());
    assert_eq!(
        serde_json::to_value(&settings).unwrap()["feishu_profile"],
        serde_json::Value::Null
    );
}

#[test]
fn general_files_default_off_in_old_snapshots_and_round_trip_only_when_enabled() {
    let old = settings_json();
    assert!(old.get("general_attachments_enabled").is_none());
    let mut settings: ExternalAccessSettings = serde_json::from_value(old.clone()).unwrap();
    assert!(!settings.general_attachments_enabled);
    settings.general_attachments_enabled = true;
    let enabled = serde_json::to_value(&settings).unwrap();
    assert_eq!(enabled["general_attachments_enabled"], true);
    assert_eq!(
        serde_json::from_value::<ExternalAccessSettings>(enabled).unwrap(),
        settings
    );
    settings.general_attachments_enabled = false;
    assert_eq!(serde_json::to_value(settings).unwrap(), old);
}

#[test]
fn feishu_scope_serialization_defaults_to_private_and_audience_controls_reconnect() {
    let old: ExternalAccessSettings = serde_json::from_value(serde_json::json!({
        "feishu_profile":"team-a", "feishu_app_id":"cli_a", "feishu_reconnect":["team-a"]
    }))
    .unwrap();
    assert_eq!(
        old.feishu_binding("team-a").unwrap().scope,
        FeishuScope::PrivateOnly
    );
    let mut first = binding("team-a", "cli_a");
    first.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_a".into(),
    };
    first.group_name = Some("Group A".into());
    let mut second = binding("team-b", "cli_b");
    second.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_b".into(),
    };
    let mut both = ExternalAccessSettings::from_feishu_bindings([first.clone(), second]).unwrap();
    assert!(ExternalAccessSettings::retain_reconnect(&old, &both).is_empty());
    both.feishu_reconnect.push("team-a".into());
    let restored: ExternalAccessSettings =
        serde_json::from_value(serde_json::to_value(&both).unwrap()).unwrap();
    assert_eq!(restored, both);
    first.group_name = Some("Updated label".into());
    let rename = ExternalAccessSettings::from_feishu_bindings([first.clone()]).unwrap();
    assert_eq!(
        ExternalAccessSettings::retain_reconnect(&both, &rename),
        ["team-a"]
    );
    first.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_new".into(),
    };
    let moved = ExternalAccessSettings::from_feishu_bindings([first]).unwrap();
    assert!(ExternalAccessSettings::retain_reconnect(&both, &moved).is_empty());
    assert!(ExternalAccessSettings::retain_reconnect(&both, &old).is_empty());
}
