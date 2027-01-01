//! Decisions for rendering the existing native MCP configuration.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mcp_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct McpServerFields<'a> {
    pub name: Option<&'a str>,
    pub transport: Option<&'a str>,
    pub url: Option<&'a str>,
    pub command: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum McpServerPlan<'a> {
    MissingObject,
    MissingName,
    MissingHttpUrl,
    MissingCommand,
    Unsupported(&'a str),
    Http { url: &'a str, required: bool },
    Stdio { command: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mcp_server_rule(&fields, result)))]
pub fn plan_mcp_server(fields: Option<McpServerFields<'_>>) -> McpServerPlan<'_> {
    let Some(fields) = fields else {
        return McpServerPlan::MissingObject;
    };
    let Some(name) = fields.name else {
        return McpServerPlan::MissingName;
    };
    let transport = fields.transport.unwrap_or("stdio");
    if transport == "http" {
        match fields.url {
            Some(url) => McpServerPlan::Http {
                url,
                required: name == "cma_access",
            },
            None => McpServerPlan::MissingHttpUrl,
        }
    } else if transport == "stdio" {
        match fields.command {
            Some(command) => McpServerPlan::Stdio { command },
            None => McpServerPlan::MissingCommand,
        }
    } else {
        McpServerPlan::Unsupported(transport)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeaderRefusal {
    MissingObject,
    MissingName,
    MissingValue,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_http_header_rule(fields, result)))]
pub fn require_http_header<'a>(
    fields: Option<(Option<&'a str>, Option<&'a str>)>,
) -> Result<(&'a str, &'a str), HeaderRefusal> {
    let Some((name, value)) = fields else {
        return Err(HeaderRefusal::MissingObject);
    };
    let Some(name) = name else {
        return Err(HeaderRefusal::MissingName);
    };
    let Some(value) = value else {
        return Err(HeaderRefusal::MissingValue);
    };
    Ok((name, value))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stdio_env_pair_rule(name, value, result)))]
pub fn stdio_env_pair<'a>(
    name: Option<&'a str>,
    value: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    match (name, value) {
        (Some(name), Some(value)) => Some((name, value)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mcp_include_config_rule(count, result)))]
pub fn include_mcp_config(count: usize) -> bool {
    count > 0
}
