use serde_json::json;
use timem_ui_contract::skills::{SkillAction, SkillResult};

#[test]
fn skill_enabled_count_is_a_summary_without_entries_or_paths() {
    let action: SkillAction = serde_json::from_value(json!({"op":"enabled_count"})).unwrap();
    assert!(matches!(action, SkillAction::EnabledCount));
    assert_eq!(
        serde_json::to_value(SkillResult::EnabledCount { count: 12 }).unwrap(),
        json!({"kind":"enabled_count","count":12})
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
