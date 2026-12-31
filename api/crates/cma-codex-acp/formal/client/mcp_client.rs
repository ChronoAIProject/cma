use cma_codex_acp::{
    include_mcp_config, plan_mcp_server, require_http_header, stdio_env_pair, HeaderRefusal,
    McpServerFields, McpServerPlan,
};
use vstd::prelude::*;

verus! {

pub fn mcp_transport_preserves_required_server_and_missing_field() {
    let required = plan_mcp_server(Some(McpServerFields {
        name: Some("cma_access"), transport: Some("http"), url: Some("https://example.test"),
        command: None,
    }));
    let optional = plan_mcp_server(Some(McpServerFields {
        name: Some("other"), transport: Some("http"), url: Some("https://example.test"),
        command: None,
    }));
    let bad_http = plan_mcp_server(Some(McpServerFields {
        name: Some("cma_access"), transport: Some("http"), url: None, command: Some("run"),
    }));
    let unknown = plan_mcp_server(Some(McpServerFields {
        name: Some("cma_access"), transport: Some("sse"), url: Some("https://example.test"), command: Some("run"),
    }));
    let missing_name = plan_mcp_server(Some(McpServerFields {
        name: None, transport: Some("sse"), url: None, command: None,
    }));
    assert(required == McpServerPlan::Http { url: "https://example.test", required: true } && optional == McpServerPlan::Http { url: "https://example.test", required: false } && bad_http is MissingHttpUrl && unknown == McpServerPlan::Unsupported("sse") && missing_name is MissingName); // checks mcp_server_rule as mcp-server with mcp::mcp_transport_preserves_required_server_and_missing_field in mcp_transport_distinguishes_fields_and_refusals
}

pub fn header_checks_name_before_value() {
    let missing_object = require_http_header(None);
    let missing_name = require_http_header(Some((None, None)));
    let missing_value = require_http_header(Some((Some("X"), None)));
    let complete = require_http_header(Some((Some("X"), Some("value"))));
    assert(missing_object == Err(HeaderRefusal::MissingObject) && missing_name == Err(HeaderRefusal::MissingName) && missing_value == Err(HeaderRefusal::MissingValue) && complete == Ok(("X", "value"))); // checks required_http_header_rule as mcp-header with mcp::header_checks_name_before_value in mcp_config_handles_header_and_env_presence
    let present = stdio_env_pair(Some("KEY"), Some("value"));
    let absent = stdio_env_pair(None, Some("value"));
    assert(present == Some(("KEY", "value")) && absent.is_none()); // checks stdio_env_pair_rule as stdio-env-pair with mcp::header_checks_name_before_value in mcp_config_handles_header_and_env_presence
}

pub fn empty_config_components_are_omitted() {
    let empty = include_mcp_config(0);
    let nonempty = include_mcp_config(1);
    assert(!empty && nonempty); // checks mcp_include_config_rule as mcp-include-config with mcp::empty_config_components_are_omitted in mcp_config_handles_header_and_env_presence
}

}
