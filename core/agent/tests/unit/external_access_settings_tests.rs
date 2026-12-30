//! External access settings of a Session: the single-binding fields every
//! Host knows, the multi-binding list, and the structural bounds a corrupt or
//! hostile record must not escape.
use crate::session_store::{
    ExternalAccessSettings, FeishuBinding, FeishuScope, MAX_FEISHU_GROUPS_PER_BINDING,
};

fn binding(profile: &str, app_id: &str) -> FeishuBinding {
    FeishuBinding {
        profile: profile.to_owned(),
        app_id: Some(app_id.to_owned()),
        scope: Default::default(),
        group_name: None,
        group_names: std::collections::BTreeMap::new(),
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

#[test]
fn feishu_multi_group_scope_is_a_canonical_bounded_exact_id_list() {
    let scope = FeishuScope::from_groups(["oc_b", "oc_a", "oc_c"]).unwrap();
    // Canonical: sorted, whatever order the IDs were chosen in.
    assert_eq!(
        serde_json::to_value(&scope).unwrap(),
        serde_json::json!({"mode":"private_and_groups","chat_ids":["oc_a","oc_b","oc_c"]})
    );
    assert_eq!(
        scope,
        FeishuScope::from_groups(["oc_c", "oc_a", "oc_b"]).unwrap(),
        "an order-only difference is no difference in authority"
    );
    assert!(scope.contains_group("oc_b") && !scope.contains_group("oc_d"));
    assert!(
        scope.group_id().is_none(),
        "the first of several is never \"the\" group"
    );
    assert_eq!(scope.groups(), ["oc_a", "oc_b", "oc_c"]);
    // One group stays the one-group shape; two or more is the list shape.
    assert_eq!(
        FeishuScope::from_groups(["oc_a"]).unwrap(),
        FeishuScope::PrivateAndGroup {
            chat_id: "oc_a".into()
        }
    );
    // Nothing to select, a duplicate, a malformed ID and an over-bound list
    // are refused, never silently narrowed.
    assert!(FeishuScope::from_groups(Vec::<&str>::new()).is_none());
    assert!(FeishuScope::from_groups(["oc_a", "oc_a"]).is_none());
    assert!(FeishuScope::from_groups(["oc_a", "bad"]).is_none());
    let over = (0..=MAX_FEISHU_GROUPS_PER_BINDING).map(|i| format!("oc_{i}"));
    assert!(FeishuScope::from_groups(over).is_none());
    let at_bound = (0..MAX_FEISHU_GROUPS_PER_BINDING).map(|i| format!("oc_{i}"));
    assert!(FeishuScope::from_groups(at_bound).unwrap().valid());
    // Deserialization canonicalizes an unsorted stored list and refuses
    // a duplicate, a malformed ID, a single-element list (that is the
    // one-group shape) and an unknown field.
    let unsorted: FeishuScope = serde_json::from_value(serde_json::json!({
        "mode":"private_and_groups","chat_ids":["oc_b","oc_a"]
    }))
    .unwrap();
    assert_eq!(unsorted.groups(), ["oc_a", "oc_b"]);
    for bad in [
        serde_json::json!({"mode":"private_and_groups","chat_ids":["oc_a","oc_a"]}),
        serde_json::json!({"mode":"private_and_groups","chat_ids":["oc_a","x"]}),
        serde_json::json!({"mode":"private_and_groups","chat_ids":["oc_a"]}),
        serde_json::json!({"mode":"private_and_groups","chat_ids":[]}),
        serde_json::json!({"mode":"private_and_groups","chat_ids":["oc_a","oc_b"],"group_names":{}}),
    ] {
        let accepted = serde_json::from_value::<FeishuScope>(bad.clone()).is_ok();
        assert!(!accepted, "accepted {bad}");
    }
    // An over-bound wire list is read as sent — never normalized into a
    // smaller valid scope (a duplicate stays a duplicate) — and is never
    // valid, so the Host can answer the specific limit code.
    let mut raw = vec!["oc_a".to_owned(); MAX_FEISHU_GROUPS_PER_BINDING + 1];
    raw[1] = "oc_b".into();
    let over: FeishuScope = serde_json::from_value(serde_json::json!({
        "mode":"private_and_groups","chat_ids":raw
    }))
    .unwrap();
    assert!(over.over_group_limit());
    assert!(!over.valid());
    assert_eq!(over.groups().len(), MAX_FEISHU_GROUPS_PER_BINDING + 1);
    assert!(
        ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
            scope: over,
            ..binding("team-a", "cli_a")
        }])
        .is_err()
    );
    // A one-group record still reads and writes exactly as before.
    let single: FeishuScope = serde_json::from_value(serde_json::json!({
        "mode":"private_and_group","chat_id":"oc_a"
    }))
    .unwrap();
    assert_eq!(
        serde_json::to_value(&single).unwrap(),
        serde_json::json!({"mode":"private_and_group","chat_id":"oc_a"})
    );
}

#[test]
fn feishu_multi_group_names_are_presentation_and_never_authority() {
    let mut first = binding("team-a", "cli_a");
    first.scope = FeishuScope::from_groups(["oc_a", "oc_b"]).unwrap();
    first.group_names = [
        ("oc_a".to_owned(), "Group A".to_owned()),
        ("oc_b".to_owned(), "Group B".to_owned()),
    ]
    .into();
    let saved = ExternalAccessSettings::from_feishu_bindings([first.clone()]).unwrap();
    assert_eq!(saved.feishu_group_names.len(), 2);
    assert!(
        saved.feishu_group_name.is_none(),
        "the list shape carries no single name"
    );
    assert_eq!(
        saved.feishu_binding("team-a").unwrap().group_names,
        first.group_names
    );
    // A renamed group keeps the connection: authority is IDs only.
    let mut renamed = first.clone();
    renamed.group_names.insert("oc_a".into(), "Renamed".into());
    assert!(first.same_authority(&renamed));
    let next = ExternalAccessSettings::from_feishu_bindings([renamed.clone()]).unwrap();
    let mut old = ExternalAccessSettings::from_feishu_bindings([first.clone()]).unwrap();
    old.feishu_reconnect = vec!["team-a".into()];
    assert_eq!(
        ExternalAccessSettings::retain_reconnect(&old, &next),
        ["team-a"]
    );
    // Adding or removing one ID changes authority and drops the intent.
    // Narrowing through `set_scope` drops the name of the group that left;
    // assigning the scope alone would leave a stray name, which the
    // constructor refuses (below) rather than silently drop.
    let mut removed = renamed.clone();
    removed.set_scope(FeishuScope::from_groups(["oc_a"]).unwrap());
    assert!(removed.group_names.is_empty());
    assert_eq!(removed.group_name.as_deref(), Some("Renamed"));
    assert!(!renamed.same_authority(&removed));
    let narrowed = ExternalAccessSettings::from_feishu_bindings([removed]).unwrap();
    assert!(ExternalAccessSettings::retain_reconnect(&old, &narrowed).is_empty());
    // A name for an ID outside the audience is refused, not dropped.
    let mut stray = first.clone();
    stray.group_names.insert("oc_z".into(), "Stray".into());
    assert_eq!(
        ExternalAccessSettings::from_feishu_bindings([stray]).unwrap_err(),
        "feishu_group_invalid"
    );
    // The single shape carries one name and no list; the list shape no single name.
    let mut mixed = binding("team-a", "cli_a");
    mixed.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_a".into(),
    };
    mixed.group_name = Some("Group A".into());
    mixed.group_names.insert("oc_a".into(), "Group A".into());
    assert_eq!(
        ExternalAccessSettings::from_feishu_bindings([mixed]).unwrap_err(),
        "feishu_group_invalid"
    );
    // Display names have their own budget and never crowd IDs out of the
    // authority budget, and they never refuse a save: when they exceed it,
    // names are dropped (the projection shows the ID) and every binding and
    // chat ID stays exactly as requested.
    let ids: Vec<String> = (0..50).map(|i| format!("oc_{i}")).collect();
    let mut many = binding("team-a", "cli_a");
    many.scope = FeishuScope::from_groups(ids.clone()).unwrap();
    many.group_names = ids
        .iter()
        .map(|id| (id.clone(), "名".repeat(120)))
        .collect();
    let trimmed = ExternalAccessSettings::from_feishu_bindings([many.clone()]).unwrap();
    assert_eq!(trimmed.feishu_binding("team-a").unwrap().scope, many.scope);
    assert!(trimmed.feishu_group_names_bytes().is_some());
    assert!(trimmed.feishu_binding("team-a").unwrap().group_names.len() < 50);
    // Later bindings lose their names first: a first binding's single name
    // survives while an over-budget later list is trimmed to what fits.
    let mut late = binding("team-b", "cli_b");
    late.scope = FeishuScope::from_groups((0..100).map(|i| format!("oc_{i}"))).unwrap();
    late.group_names = (0..100)
        .map(|i| (format!("oc_{i}"), "名".repeat(120)))
        .collect();
    let mut first_small = binding("team-a", "cli_a");
    first_small.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_a".into(),
    };
    first_small.group_name = Some("Group A".into());
    let pair = ExternalAccessSettings::from_feishu_bindings([first_small, late]).unwrap();
    assert_eq!(pair.feishu_group_name.as_deref(), Some("Group A"));
    assert!(pair.feishu_bindings[0].group_names.len() < 100);
    assert!(pair.feishu_group_names_bytes().is_some());
    many.group_names = ids
        .iter()
        .map(|id| (id.clone(), format!("Group {}", &id[3..])))
        .collect();
    let settings = ExternalAccessSettings::from_feishu_bindings([many]).unwrap();
    assert!(settings.feishu_bindings_bytes().unwrap() < 8 * 1024);
    assert!(settings.feishu_group_names_bytes().is_some());
    let round: ExternalAccessSettings =
        serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
    assert_eq!(round, settings);
    assert_eq!(
        round.feishu_binding("team-a").unwrap().scope.groups().len(),
        50
    );
    // The per-binding bound itself is accepted: 200 IDs with short names.
    let ids: Vec<String> = (0..MAX_FEISHU_GROUPS_PER_BINDING)
        .map(|i| format!("oc_{i}"))
        .collect();
    let mut full = binding("team-a", "cli_a");
    full.scope = FeishuScope::from_groups(ids.clone()).unwrap();
    full.group_names = ids.iter().map(|id| (id.clone(), id.clone())).collect();
    let full = ExternalAccessSettings::from_feishu_bindings([full]).unwrap();
    assert_eq!(
        full.feishu_binding("team-a").unwrap().scope.groups().len(),
        MAX_FEISHU_GROUPS_PER_BINDING
    );
    assert_eq!(
        full.feishu_binding("team-a").unwrap().group_names.len(),
        MAX_FEISHU_GROUPS_PER_BINDING
    );
}

#[test]
fn feishu_set_scope_keeps_only_the_presentation_that_still_applies() {
    let mut b = binding("team-a", "cli_a");
    b.scope = FeishuScope::PrivateAndGroup {
        chat_id: "oc_a".into(),
    };
    b.group_name = Some("Group A".into());
    // Single → multi: the single name becomes the name of its ID.
    b.set_scope(FeishuScope::from_groups(["oc_a", "oc_b"]).unwrap());
    assert!(b.group_name.is_none());
    assert_eq!(
        b.group_names.get("oc_a").map(String::as_str),
        Some("Group A")
    );
    // Multi → single: the list collapses to that one name.
    b.set_scope(FeishuScope::PrivateAndGroup {
        chat_id: "oc_a".into(),
    });
    assert!(b.group_names.is_empty());
    assert_eq!(b.name_of("oc_a"), Some("Group A"));
    // Clearing drops every name.
    b.set_scope(FeishuScope::PrivateOnly);
    assert!(b.group_name.is_none() && b.group_names.is_empty());
    assert!(ExternalAccessSettings::from_feishu_bindings([b]).is_ok());
}
