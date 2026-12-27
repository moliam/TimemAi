fn main() {
    let resources = [
        "../../resources/system_prompt/system_prompt.md",
        "../../resources/reminder_tips.json",
        "../../resources/protocol/json/response_protocol.md",
        "../../resources/protocol/json/response_schema_summary.json",
        "../../resources/protocol/xml/response_protocol.md",
        "../../resources/capabilities/tools/capmgr.yaml",
        "../../resources/capabilities/tools/memmgr.yaml",
        "../../resources/capabilities/skills/timem_diagram/SKILL.md",
        "../../resources/capabilities/skills/timem-aboutme/SKILL.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/team-lead.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/team-member.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/external-reception.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/endpoint-authoring.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/endpoint-switching.md",
        "../../resources/capabilities/skills/timem-aboutme/guides/feishu-connection.md",
        "../../resources/capabilities/tools/endpoint.yaml",
        "../../resources/capabilities/skills/timem_diagram/cli.rs",
        "../../resources/capabilities/skills/timem-aboutme/cli.rs",
        "../../resources/capabilities/tools/emit_content.yaml",
        "../../resources/capabilities/tools/readfile.yaml",
        "../../resources/capabilities/tools/platform/unix/run_bash.yaml",
        "../../resources/capabilities/tools/platform/windows/run_powershell.yaml",
        "../../resources/capabilities/tools/self_tool.yaml",
        "../../resources/capabilities/tools/toolgen.yaml",
    ];

    for resource in resources {
        println!("cargo:rerun-if-changed={resource}");
    }
}
