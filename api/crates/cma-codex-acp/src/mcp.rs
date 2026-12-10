use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::jsonrpc::RpcError;

pub fn create_mcp_server_config(server: &Value) -> Result<Value, RpcError> {
    let Some(obj) = server.as_object() else {
        return Err(RpcError::invalid_params("MCP server must be an object"));
    };
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("MCP server missing name"))?;
    let server_type = obj.get("type").and_then(Value::as_str).unwrap_or("stdio");
    match server_type {
        "http" => {
            let url = obj
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::invalid_params("HTTP MCP server missing url"))?;
            let mut config = Map::new();
            // CMA's permission request capability must be usable before the
            // first turn. Codex otherwise omits optional servers after 1s.
            if name == "cma_access" {
                config.insert("required".into(), Value::Bool(true));
            }
            config.insert("url".into(), Value::String(url.to_owned()));
            if let Some(headers) = obj.get("headers").and_then(Value::as_array) {
                let mut http_headers = Map::new();
                for header in headers {
                    let Some(h_obj) = header.as_object() else {
                        return Err(RpcError::invalid_params("MCP header must be an object"));
                    };
                    let key = h_obj
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| RpcError::invalid_params("MCP header missing name"))?;
                    let val = h_obj
                        .get("value")
                        .and_then(Value::as_str)
                        .ok_or_else(|| RpcError::invalid_params("MCP header missing value"))?;
                    http_headers.insert(key.to_owned(), Value::String(val.to_owned()));
                }
                if !http_headers.is_empty() {
                    config.insert("http_headers".into(), Value::Object(http_headers));
                }
            }
            Ok(Value::Object(config))
        }
        "stdio" => {
            let command = obj
                .get("command")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::invalid_params("stdio MCP server missing command"))?;
            let mut config = Map::new();
            config.insert("command".into(), Value::String(command.to_owned()));
            if let Some(args) = obj.get("args").and_then(Value::as_array) {
                config.insert("args".into(), Value::Array(args.clone()));
            }
            if let Some(env_arr) = obj.get("env").and_then(Value::as_array) {
                let mut env_map = Map::new();
                for entry in env_arr {
                    if let (Some(k), Some(v)) = (
                        entry.get("name").and_then(Value::as_str),
                        entry.get("value").and_then(Value::as_str),
                    ) {
                        env_map.insert(k.to_owned(), Value::String(v.to_owned()));
                    }
                }
                if !env_map.is_empty() {
                    config.insert("env".into(), Value::Object(env_map));
                }
            } else if let Some(env_obj) = obj.get("env").and_then(Value::as_object) {
                if !env_obj.is_empty() {
                    config.insert("env".into(), Value::Object(env_obj.clone()));
                }
            }
            Ok(Value::Object(config))
        }
        other => Err(RpcError::invalid_params(format!(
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
        if !dirs.is_empty() {
            config.insert("additional_directories".into(), Value::Array(dirs.clone()));
        }
    }
    if !mcp_servers.is_empty() {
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
