use serde_json::json;
use timem_ui_contract::skills::{SkillAction, SkillResult};

#[test]
fn skill_enabled_count_is_a_summary_without_entries_or_paths() {
    let action: SkillAction = serde_json::from_value(json!({"op":"enabled_count"})).unwrap();
    assert!(matches!(action, SkillAction::EnabledCount));
    assert_eq!(
        serde_json::to_value(SkillResult::EnabledCount {
            count: 12,
            inactive_count: 2
        })
        .unwrap(),
        json!({"kind":"enabled_count","count":12,"inactive_count":2})
    );
}

#[test]
fn skill_preview_is_identity_based_and_never_a_path_request() {
    let action: SkillAction = serde_json::from_value(json!({"op":"content","id":"abc"})).unwrap();
    assert!(matches!(action,SkillAction::Content{id} if id=="abc"));
    assert!(serde_json::from_value::<SkillAction>(
        json!({"op":"content","id":"abc","path":"elsewhere"})
    )
    .is_err());
    assert_eq!(
        serde_json::to_value(SkillResult::Content {
            path: "SKILL.md".into(),
            text: "file".into()
        })
        .unwrap(),
        json!({"kind":"content","path":"SKILL.md","text":"file"})
    );
}

#[test]
fn default_skill_actions_are_not_session_or_path_commands() {
    use timem_ui_contract::skills::DefaultSkillAction;
    for action in [
        json!({"op":"scan"}),
        json!({"op":"apply_all", "revision":"snapshot"}),
        json!({"op":"toggle", "id":"id", "enabled":true}),
        json!({"op":"forget", "name":"lost"}),
        json!({"op":"content", "id":"id"}),
    ] {
        let parsed: DefaultSkillAction = serde_json::from_value(action.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), action);
    }
    for action in [
        json!({"op":"apply_all"}),
        json!({"op":"apply_all", "revision":"snapshot", "session_id":"s"}),
        json!({"op":"apply_all", "revision":"snapshot", "choices":[]}),
        json!({"op":"share","target_session_id":"s"}),
        json!({"op":"add_directory", "path":"project"}),
        json!({"op":"toggle", "id":"id", "enabled":true,"path":"file"}),
    ] {
        assert!(serde_json::from_value::<DefaultSkillAction>(action).is_err());
    }
}

#[test]
fn reload_scope_defaults_to_all_and_apply_requires_both_reviewed_ids() {
    use timem_ui_contract::skills::SkillReloadScope;
    let action = serde_json::from_value::<SkillAction>(
        json!({"op":"reload_apply","id":"current","previous_id":"old"}),
    )
    .unwrap();
    assert!(
        matches!(action, SkillAction::ReloadApply { scope: SkillReloadScope::AllConsumers, id, previous_id } if id == "current" && previous_id == "old")
    );
    let local = serde_json::from_value::<SkillAction>(
        json!({"op":"reload_apply","id":"current","previous_id":"old","scope":"current_agent"}),
    )
    .unwrap();
    assert!(matches!(
        local,
        SkillAction::ReloadApply {
            scope: SkillReloadScope::CurrentAgent,
            ..
        }
    ));
    for malformed in [
        json!({"op":"reload_apply","id":"current"}),
        json!({"op":"reload_apply","id":"current","previous_id":"old","scope":"team"}),
        json!({"op":"reload_preview","id":"current","path":"outside"}),
    ] {
        assert!(serde_json::from_value::<SkillAction>(malformed).is_err());
    }
}
