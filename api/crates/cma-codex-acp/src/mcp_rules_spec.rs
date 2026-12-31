verus! {

pub open spec fn is_http(transport: Option<&str>) -> bool {
    transport matches Some(kind) && kind@ == "http"@
}

pub open spec fn is_stdio(transport: Option<&str>) -> bool {
    transport is None || (transport matches Some(kind) && kind@ == "stdio"@)
}

pub open spec fn mcp_server_rule(fields: &Option<McpServerFields<'_>>, result: McpServerPlan<'_>) -> bool {
    match fields {
        None => result is MissingObject,
        Some(input) => match input.name {
            None => result is MissingName,
            Some(name) => match result {
                McpServerPlan::MissingObject | McpServerPlan::MissingName => false,
                McpServerPlan::MissingHttpUrl => is_http(input.transport) && input.url is None,
                McpServerPlan::MissingCommand => is_stdio(input.transport) && input.command is None,
                McpServerPlan::Unsupported(kind) => !is_http(input.transport) && !is_stdio(input.transport)
                    && input.transport == Some(kind),
                McpServerPlan::Http { url, required } => is_http(input.transport)
                    && input.url == Some(url) && required == (name@ == "cma_access"@),
                McpServerPlan::Stdio { command } => is_stdio(input.transport) && input.command == Some(command),
            },
        },
    }
}

pub open spec fn required_http_header_rule(
    fields: Option<(Option<&str>, Option<&str>)>, result: Result<(&str, &str), HeaderRefusal>,
) -> bool {
    match result {
        Err(HeaderRefusal::MissingObject) => fields is None,
        Err(HeaderRefusal::MissingName) => fields matches Some((None, _)),
        Err(HeaderRefusal::MissingValue) => fields matches Some((Some(_), None)),
        Ok((name, value)) => fields == Some((Some(name), Some(value))),
    }
}

pub open spec fn stdio_env_pair_rule(name: Option<&str>, value: Option<&str>, result: Option<(&str, &str)>) -> bool {
    &&& result is Some <==> name is Some && value is Some
    &&& result matches Some((key, content)) ==> name == Some(key) && value == Some(content)
}

pub open spec fn mcp_include_config_rule(count: usize, result: bool) -> bool {
    result <==> count != 0
}

}
