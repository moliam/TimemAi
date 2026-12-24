use timem_ui_contract::preferences::{AssistantResponseFormat, InterfacePreferences};

#[test]
fn interface_preferences_have_stable_wire_values_and_backward_compatible_defaults() {
    assert_eq!(
        serde_json::to_string(&AssistantResponseFormat::Markdown).unwrap(),
        r#""markdown""#
    );
    assert_eq!(
        serde_json::to_string(&AssistantResponseFormat::PlainText).unwrap(),
        r#""plain_text""#
    );
    assert_eq!(
        serde_json::from_str::<InterfacePreferences>("{}").unwrap(),
        InterfacePreferences::default()
    );
    assert_eq!(
        serde_json::from_str::<InterfacePreferences>(r#"{"assistant_response_format":"markdown"}"#)
            .unwrap(),
        InterfacePreferences::markdown()
    );
    assert_eq!(
        serde_json::to_string(
            &InterfacePreferences::markdown().with_claude_codex_tool_discovery(true)
        )
        .unwrap(),
        r#"{"assistant_response_format":"markdown","claude_codex_tool_discovery":true}"#
    );
    // `choice_support` is additive: absent while false, explicit once declared,
    // and tolerated by readers that predate the field.
    assert_eq!(
        serde_json::to_string(&InterfacePreferences::markdown().with_choice_support(true)).unwrap(),
        r#"{"assistant_response_format":"markdown","claude_codex_tool_discovery":false,"choice_support":true}"#
    );
    assert_eq!(
        serde_json::from_str::<InterfacePreferences>(r#"{"choice_support":true}"#).unwrap(),
        InterfacePreferences::default().with_choice_support(true)
    );
}
