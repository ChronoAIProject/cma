use cma_runtime_wire::{
    wire::v4::{AgentStartupAccessTool, StartupAccessToolRefusal},
    RuntimeCredential,
};

const CAPABILITY: &str = "cma_at_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn build(endpoint: &str, capability: &str) -> Result<serde_json::Value, StartupAccessToolRefusal> {
    AgentStartupAccessTool::new(endpoint.into(), RuntimeCredential::new(capability)).mcp_server()
}

#[test]
fn startup_access_binds_parsed_endpoint_and_full_capability() {
    let endpoint = "https://example.test/api/v1/agent-tools";
    assert_eq!(
        build(endpoint, CAPABILITY).unwrap(),
        serde_json::json!({
            "type": "http",
            "name": "cma_access",
            "url": endpoint,
            "headers": [{"name": "Authorization", "value": format!("Bearer {CAPABILITY}")}],
        })
    );
    // The parser removes ASCII tabs, while the limit applies to the original bytes.
    let limit = format!("{endpoint}{}", "\t".repeat(2_048 - endpoint.len()));
    assert_eq!(build(&limit, CAPABILITY).unwrap()["url"], limit);
    assert_eq!(
        build(&(limit + "\t"), CAPABILITY),
        Err(StartupAccessToolRefusal)
    );
    for endpoint in [
        "relative/api/v1/agent-tools",
        "http://example.test/api/v1/agent-tools",
        "https://example.test/api/v1/agent-tools/",
        "https://alice@example.test/api/v1/agent-tools",
        "https://:secret@example.test/api/v1/agent-tools",
        "https://example.test/api/v1/agent-tools?",
        "https://example.test/api/v1/agent-tools#",
    ] {
        assert_eq!(
            build(endpoint, CAPABILITY),
            Err(StartupAccessToolRefusal),
            "{endpoint}"
        );
    }
    for capability in [
        CAPABILITY.replacen("cma_at_", "cma_ax_", 1),
        CAPABILITY[..CAPABILITY.len() - 1].into(),
        format!("{CAPABILITY}a"),
        CAPABILITY.replacen("abcdef", "Abcdef", 1),
        CAPABILITY.replacen("abcdef", "gbcdef", 1),
    ] {
        assert_eq!(build(endpoint, &capability), Err(StartupAccessToolRefusal));
    }
}
