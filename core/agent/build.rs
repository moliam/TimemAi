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
        "../../resources/capabilities/skills/self-modify/SKILL.md",
        "../../resources/capabilities/tools/endpoint.yaml",
        "../../resources/capabilities/skills/timem_diagram/cli.rs",
        "../../resources/capabilities/skills/timem_diagram/channel.rs",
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
