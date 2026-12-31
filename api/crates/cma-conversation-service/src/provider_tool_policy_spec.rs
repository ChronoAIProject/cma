verus! {

pub open spec fn provider_tool_target_rule(
    query: bool,
    scheme: bool,
    authority: bool,
    content_encoding: bool,
    allowed: bool,
) -> bool {
    allowed == (!query && !scheme && !authority && !content_encoding)
}

pub open spec fn provider_tool_setup_rule(
    version: &str,
    method: &str,
    result: Option<bool>,
) -> bool {
    let supported_version = version@ == "2.0"@;
    let setup_methods = set!["initialize"@, "ping"@, "tools/list"@, "notifications/initialized"@];
    let invocation = method@ == "tools/call"@;
    match result {
        Some(true) => supported_version && setup_methods.contains(method@),
        Some(false) => supported_version && invocation,
        None => !supported_version || (!setup_methods.contains(method@) && !invocation),
    }
}

}
