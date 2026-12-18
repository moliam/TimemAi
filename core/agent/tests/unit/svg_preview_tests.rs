use super::*;

#[test]
fn static_svg_geometry_and_resources_are_checked() {
    let example = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 220">
  <rect width="480" height="220" fill="#f7fafc"/>
  <circle cx="132" cy="98" r="60" fill="#cce5ff" stroke="#19548c" stroke-width="2"/>
  <path d="M132 98 L192 98" stroke="#19548c" stroke-width="3"/>
  <text x="162" y="87" font-size="16" text-anchor="middle" fill="#143857">r</text>
  <text x="240" y="105" font-size="22" fill="#143857">Area = π r²</text>
</svg>"##;
    assert_eq!(validate(example), Ok((480, 220)));
    for element in [
        "<script/>",
        "<image href='https://invalid.example' />",
        "<g onload='alert(1)'/>",
        "<rect width='2' height='2' style='fill:red'/>",
        "<text x='1' y='2' fill='url(#a)'>bad</text>",
        "<foreignObject/>",
        "<svg/>",
        "<path d='M 0 1 L'/>",
        "<path d='M 0 1 L1e999 2'/>",
        "<circle r='NaN'/>",
        "<rect width='4'/>",
        "<use/>",
        "<g xmlns='urn:other'/>",
        "<g><animate/></g>",
        "<?xml-stylesheet?>",
        "<!DOCTYPE a>",
    ] {
        let input = format!("<svg xmlns='{SVG}' viewBox='0 0 400 200'>{element}</svg>");
        assert!(validate(&input).is_err(), "{element}");
    }
    for invalid in [
        example.replace("480 220", "2048 2048"),
        example.repeat(60),
        example.replace("</svg>", &format!("{}</svg>", "<g/>".repeat(160))),
    ] {
        assert!(validate(&invalid).is_err());
    }
}

#[test]
fn only_automatic_render_probe_replies_are_valid() {
    // The user never decides: only the background probe may answer, and only
    // with the two verdicts it can produce on its own.
    assert!(valid_reply(
        HostDecision::Accept,
        &json!({"result":"confirmed"})
    ));
    assert!(valid_reply(
        HostDecision::Decline,
        &json!({"result":"render_failed"})
    ));
    for data in [
        json!({"result":"confirmed","source":"x"}),
        json!({"result":"revise","feedback":"move label"}),
        json!({"result":"declined"}),
        json!({"result":"confirmed","feedback":"x"}),
    ] {
        for decision in [HostDecision::Accept, HostDecision::Decline] {
            assert!(!valid_reply(decision, &data), "{data}");
        }
    }
    assert!(!valid_reply(
        HostDecision::Decline,
        &json!({"result":"confirmed"})
    ));
    assert!(!valid_reply(
        HostDecision::Accept,
        &json!({"result":"render_failed"})
    ));
    let mut payload = json!({"request_id":"svg_0123456789abcdef0123456789abcdef","status":"confirmed","diagram":{"width":200,"height":100,"source":format!("<svg xmlns='{SVG}' viewBox='0 0 200 100'><circle r='10'/></svg>")}});
    assert!(confirmed_source(&payload).is_some());
    payload["diagram"]["height"] = json!(102);
    assert!(confirmed_source(&payload).is_none());
}

#[test]
fn diagram_source_round_trips_through_existing_inline_shell_protocols() {
    use crate::{capability::CapabilityRegistry, response_protocol::ResponseProtocolKind};
    let registry = CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    );
    let shell = "run_bash";
    let source =
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><circle r='20'/></svg>";
    let command = format!("\"$TIMEM_CLI\" diagram draw svg <<'DIAGRAM'\n{source}\nDIAGRAM");
    let xml = format!("<ASSISTANT><free_talk></free_talk><actions><{shell}><cmd><![CDATA[{command}]]></cmd></{shell}></actions></ASSISTANT>");
    let json = json!({"status":"working","free_talk":"","working_still_action":[{(shell):{"cmd":command}}]}).to_string();
    for (protocol, text) in [
        (ResponseProtocolKind::Xml, xml),
        (ResponseProtocolKind::Json, json),
    ] {
        let result = protocol.suite().parse(&text, &registry);
        assert_eq!(result.next_actions.len(), 1);
        assert_eq!(result.next_actions[0].raw_input["cmd"], command);
    }
    for tool in ["draw", "publish"] {
        assert!(!registry.contains_tool(tool));
        assert!(registry
            .validate_action_input(tool, &json!({"source":"draft","confirmed":true}))
            .is_err());
    }
}
