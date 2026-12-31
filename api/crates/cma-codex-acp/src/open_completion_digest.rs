use std::path::Path;

use cma_codex_acp::{
    match_sent_server, native_open_effects, open_binding_encoded_size, open_binding_inventory,
    open_bound_probe, open_read_challenge, open_read_fields, open_server_observation,
    valid_binding_servers, BindingInventory, BoundOpenProbe, OpenKind, QueuedTarget,
    ReadOpenRefusal, SessionVersion,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::jsonrpc::RpcError;

#[derive(Debug, Clone)]
pub struct BindingSnapshot {
    pub cwd: String,
    pub mcp_servers: Vec<Value>,
    pub digest: String,
}

pub fn canonical_json(value: &Value) -> Result<String, RpcError> {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            let mut out = String::from("{");
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let encoded_key = serde_json::to_string(key)
                    .map_err(|_| RpcError::internal_error("Key serialization failed"))?;
                out.push_str(&encoded_key);
                out.push(':');
                out.push_str(&canonical_json(&map[key])?);
            }
            out.push('}');
            Ok(out)
        }
        Value::Array(items) => {
            let mut out = String::from("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&canonical_json(item)?);
            }
            out.push(']');
            Ok(out)
        }
        _ => serde_json::to_string(value)
            .map_err(|_| RpcError::internal_error("Value serialization failed")),
    }
}

#[cfg(test)]
pub fn binding_digest(cwd: &str, mcp_servers: &[Value]) -> Result<String, RpcError> {
    let encoded = canonical_json(&json!({ "cwd": cwd, "mcpServers": mcp_servers }))?;
    Ok(format!("v1:{:x}", Sha256::digest(encoded.as_bytes())))
}

pub fn snapshot(params: &Value) -> Option<BindingSnapshot> {
    let cwd = params.get("cwd").and_then(Value::as_str)?;
    if !Path::new(cwd).is_absolute() {
        return None;
    }
    let inventory = match params.get("mcpServers") {
        None | Some(Value::Null) => BindingInventory::Absent,
        Some(Value::Array(servers)) => BindingInventory::Array(servers),
        _ => BindingInventory::Malformed,
    };
    let servers = open_binding_inventory(inventory)?;
    let encoded = canonical_json(&json!({ "cwd": cwd, "mcpServers": servers })).ok()?;
    if !open_binding_encoded_size(encoded.len()) {
        return None;
    }
    let decoded = servers
        .iter()
        .map(|server| {
            let name = server.get("name").and_then(Value::as_str)?;
            Some((name, server.get("type").and_then(Value::as_str)))
        })
        .collect::<Option<Vec<_>>>()?;
    if !valid_binding_servers(&decoded) {
        return None;
    }
    let digest = format!("v1:{:x}", Sha256::digest(encoded.as_bytes()));
    Some(BindingSnapshot {
        cwd: cwd.to_owned(),
        mcp_servers: servers.to_vec(),
        digest,
    })
}

// formal: core — Decode outgoing read parameters and preserve the checked refusal order. | open_admission::open_read_fields
pub fn parse_read_params(params: &Value) -> Result<(&str, &str, &str), RpcError> {
    open_read_fields(
        params.get("sessionId").and_then(Value::as_str),
        params.get("bindingDigest").and_then(Value::as_str),
        params.get("challenge").and_then(Value::as_str),
    )
    .map_err(|refusal| {
        RpcError::invalid_params(match refusal {
            ReadOpenRefusal::Session => "Invalid sessionId",
            ReadOpenRefusal::Binding => "Invalid bindingDigest",
            ReadOpenRefusal::Challenge => "Invalid challenge",
        })
    })
}

// formal: core — Return the original challenge after validating its wire bytes. | open_admission::open_read_challenge
pub fn parse_challenge(params: &Value) -> Result<&str, RpcError> {
    open_read_challenge(params.get("challenge").and_then(Value::as_str))
        .ok_or_else(|| RpcError::invalid_params("Invalid challenge"))
}

pub fn servers_match_config(binding: &BindingSnapshot, cfg_read: &Value, config: &Value) -> bool {
    let configured = crate::mcp::config_mcp_server_names(cfg_read);
    let configured: Vec<_> = configured.iter().map(String::as_str).collect();
    let sent_servers: Vec<_> = config
        .get("mcp_servers")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|servers| servers.iter().map(|(name, body)| (name.as_str(), body)))
        .collect();
    for server in &binding.mcp_servers {
        let name = server.get("name").and_then(Value::as_str);
        let Some(sent) = open_server_observation(name, &configured, &sent_servers) else {
            return false;
        };
        let Ok(expected) = crate::mcp::create_mcp_server_config(server) else {
            return false;
        };
        if !match_sent_server(
            canonical_json(sent).ok().as_deref(),
            canonical_json(&expected).ok().as_deref(),
        ) {
            return false;
        }
    }
    true
}

pub const MAX_RECORDS: usize = 32;
pub const MAX_QUEUED: usize = 32;
pub const MAX_CLOSED_IDS: usize = 64;
pub const EVIDENCE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct SessionProbe {
    pub exists: bool,
    pub closing: bool,
    pub cwd: Option<String>,
    pub generation: u64,
    pub instance_id: u64,
}

#[derive(Debug, Clone)]
pub struct OpenRecord {
    pub session_id: String,
    pub instance_id: u64,
    pub snapshot_cwd: String,
    pub digest: String,
    pub session_generation: u64,
    pub open_generation: String,
}

pub struct ActiveOpen {
    pub kind: OpenKind,
    pub session_id: Option<String>,
    pub binding: Option<BindingSnapshot>,
    pub carried: Option<OpenRecord>,
    pub invalid: bool,
    pub closed_ids: std::collections::HashSet<String>,
    pub installs: usize,
    pub native_calls: usize,
    pub native_complete: bool,
    pub native_session_id: Option<String>,
    pub installed_instance: Option<u64>,
    pub eligible: bool,
    pub requested_generation: Option<u64>,
}

pub struct OpenInner {
    pub records: std::collections::HashMap<String, OpenRecord>,
    pub record_order: std::collections::VecDeque<String>,
    pub queued_targets: Vec<QueuedTarget>,
    pub next_ticket_id: u64,
    pub queued: usize,
    pub native_work_in_flight: usize,
    pub opening: Option<ActiveOpen>,
    pub dead: bool,
}

impl OpenInner {
    pub fn new() -> Self {
        Self {
            records: std::collections::HashMap::new(),
            record_order: std::collections::VecDeque::new(),
            queued_targets: Vec::new(),
            next_ticket_id: 1,
            queued: 0,
            native_work_in_flight: 0,
            opening: None,
            dead: false,
        }
    }

    // formal: core — Read the bound session once and check its identity and workspace. | open_admission::open_bound_probe
    pub fn record_live(
        &self,
        record: &OpenRecord,
        probe: &dyn Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) -> bool {
        if !native_open_effects(None, process_alive, self.dead).alive {
            return false;
        }
        let state = probe(&record.session_id);
        open_bound_probe(
            SessionVersion {
                generation: record.session_generation,
                instance: record.instance_id,
            },
            &record.snapshot_cwd,
            BoundOpenProbe {
                exists: state.exists,
                closing: state.closing,
                version: SessionVersion {
                    generation: state.generation,
                    instance: state.instance_id,
                },
                cwd: state.cwd.as_deref(),
            },
        )
    }
}
