use std::collections::HashSet;

use cma_codex_acp::{
    include_mcp_config, plan_mcp_server, require_http_header, stdio_env_pair, HeaderRefusal,
    McpServerFields, McpServerPlan,
};
use serde_json::{json, Map, Value};

use crate::jsonrpc::RpcError;

pub fn create_mcp_server_config(server: &Value) -> Result<Value, RpcError> {
    let obj = server.as_object();
    let plan = plan_mcp_server(obj.map(|obj| McpServerFields {
        name: obj.get("name").and_then(Value::as_str),
        transport: obj.get("type").and_then(Value::as_str),
        url: obj.get("url").and_then(Value::as_str),
        command: obj.get("command").and_then(Value::as_str),
    }));
    match plan {
        McpServerPlan::MissingObject => {
            Err(RpcError::invalid_params("MCP server must be an object"))
        }
        McpServerPlan::MissingName => Err(RpcError::invalid_params("MCP server missing name")),
        McpServerPlan::MissingHttpUrl => {
            Err(RpcError::invalid_params("HTTP MCP server missing url"))
        }
        McpServerPlan::MissingCommand => {
            Err(RpcError::invalid_params("stdio MCP server missing command"))
        }
        McpServerPlan::Http { url, required } => {
            let mut config = Map::new();
            // CMA's permission request capability must be usable before the
            // first turn. Codex otherwise omits optional servers after 1s.
            if required {
                config.insert("required".into(), Value::Bool(true));
            }
            config.insert("url".into(), Value::String(url.to_owned()));
            if let Some(headers) = server.get("headers").and_then(Value::as_array) {
                let mut http_headers = Map::new();
                for header in headers {
                    let fields = header.as_object().map(|header| {
                        (
                            header.get("name").and_then(Value::as_str),
                            header.get("value").and_then(Value::as_str),
                        )
                    });
                    let (key, val) = require_http_header(fields).map_err(|error| {
                        RpcError::invalid_params(match error {
                            HeaderRefusal::MissingObject => "MCP header must be an object",
                            HeaderRefusal::MissingName => "MCP header missing name",
                            HeaderRefusal::MissingValue => "MCP header missing value",
                        })
                    })?;
                    http_headers.insert(key.to_owned(), Value::String(val.to_owned()));
                }
                if include_mcp_config(http_headers.len()) {
                    config.insert("http_headers".into(), Value::Object(http_headers));
                }
            }
            Ok(Value::Object(config))
        }
        McpServerPlan::Stdio { command } => {
            let mut config = Map::new();
            config.insert("command".into(), Value::String(command.to_owned()));
            if let Some(args) = server.get("args").and_then(Value::as_array) {
                config.insert("args".into(), Value::Array(args.clone()));
            }
            if let Some(env_arr) = server.get("env").and_then(Value::as_array) {
                let mut env_map = Map::new();
                for entry in env_arr {
                    if let Some((k, v)) = stdio_env_pair(
                        entry.get("name").and_then(Value::as_str),
                        entry.get("value").and_then(Value::as_str),
                    ) {
                        env_map.insert(k.to_owned(), Value::String(v.to_owned()));
                    }
                }
                if include_mcp_config(env_map.len()) {
                    config.insert("env".into(), Value::Object(env_map));
                }
            } else if let Some(env_obj) = server.get("env").and_then(Value::as_object) {
                if include_mcp_config(env_obj.len()) {
                    config.insert("env".into(), Value::Object(env_obj.clone()));
                }
            }
            Ok(Value::Object(config))
        }
        McpServerPlan::Unsupported(other) => Err(RpcError::invalid_params(format!(
            "Unsupported MCP server transport: {other}"
        ))),
    }
}

pub fn build_session_config(
    additional_dirs: Option<&Value>,
    mcp_servers: &[Value],
) -> Result<Value, RpcError> {
    let mut config = Map::new();
    config.insert("analytics".into(), json!({ "enabled": false }));
    config.insert("feedback".into(), json!({ "enabled": false }));
    config.insert(
        "features".into(),
        json!({ "memories": false, "apps": false }),
    );
    if let Some(dirs) = additional_dirs.and_then(Value::as_array) {
        if include_mcp_config(dirs.len()) {
            config.insert("additional_directories".into(), Value::Array(dirs.clone()));
        }
    }
    if include_mcp_config(mcp_servers.len()) {
        let mut servers = Map::new();
        for server in mcp_servers {
            let name = server
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::invalid_params("MCP server missing name"))?;
            let rendered = create_mcp_server_config(server)?;
            servers.insert(name.to_owned(), rendered);
        }
        config.insert("mcp_servers".into(), Value::Object(servers));
    }
    Ok(Value::Object(config))
}

pub fn config_mcp_server_names(config_read: &Value) -> HashSet<String> {
    config_read
        .pointer("/config/mcp_servers")
        .and_then(Value::as_object)
        .map(|obj| obj.keys().cloned().collect())
        .unwrap_or_default()
}
