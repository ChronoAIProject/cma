use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::jsonrpc::RpcError;

const MAX_BINDING_BYTES: usize = 65_536;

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
    let servers = match params.get("mcpServers") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.clone(),
        _ => return None,
    };
    if servers.len() > 32 {
        return None;
    }
    let encoded = canonical_json(&json!({ "cwd": cwd, "mcpServers": servers })).ok()?;
    if encoded.len() > MAX_BINDING_BYTES {
        return None;
    }
    let mut seen = HashSet::new();
    let mut has_protected_http = false;
    for server in &servers {
        let name = server.get("name").and_then(Value::as_str)?;
        if !is_valid_server_name(name) || !seen.insert(name) {
            return None;
        }
        if server.get("type").and_then(Value::as_str) == Some("http")
            && matches!(name, "cma_access" | "cmaeg" | "cma_channel")
        {
            has_protected_http = true;
        }
    }
    if !has_protected_http {
        return None;
    }
    let digest = format!("v1:{:x}", Sha256::digest(encoded.as_bytes()));
    Some(BindingSnapshot {
        cwd: cwd.to_owned(),
        mcp_servers: servers,
        digest,
    })
}

pub fn is_valid_server_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn is_valid_challenge(challenge: &str) -> bool {
    (16..=128).contains(&challenge.len())
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn is_valid_digest(digest: &str) -> bool {
    digest.strip_prefix("v1:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn parse_read_params(params: &Value) -> Result<(&str, &str, &str), RpcError> {
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| RpcError::invalid_params("Invalid sessionId"))?;
    let digest = params
        .get("bindingDigest")
        .and_then(Value::as_str)
        .filter(|d| is_valid_digest(d))
        .ok_or_else(|| RpcError::invalid_params("Invalid bindingDigest"))?;
    let challenge = params
        .get("challenge")
        .and_then(Value::as_str)
        .filter(|c| is_valid_challenge(c))
        .ok_or_else(|| RpcError::invalid_params("Invalid challenge"))?;
    Ok((session_id, digest, challenge))
}

pub fn parse_challenge(params: &Value) -> Result<&str, RpcError> {
    params
        .get("challenge")
        .and_then(Value::as_str)
        .filter(|c| is_valid_challenge(c))
        .ok_or_else(|| RpcError::invalid_params("Invalid challenge"))
}

pub fn servers_match_config(binding: &BindingSnapshot, cfg_read: &Value, config: &Value) -> bool {
    let configured = crate::mcp::config_mcp_server_names(cfg_read);
    let sent_servers = config.get("mcp_servers").and_then(Value::as_object);
    for server in &binding.mcp_servers {
        let Some(name) = server.get("name").and_then(Value::as_str) else {
            return false;
        };
        if configured.contains(name) {
            return false;
        }
        let Some(sent) = sent_servers.and_then(|m| m.get(name)) else {
            return false;
        };
        let Ok(expected) = crate::mcp::create_mcp_server_config(server) else {
            return false;
        };
        if canonical_json(sent).ok() != canonical_json(&expected).ok() {
            return false;
        }
    }
    true
}

pub const MAX_RECORDS: usize = 32;
pub const MAX_QUEUED: usize = 32;
pub const MAX_CLOSED_IDS: usize = 64;
pub const EVIDENCE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    New,
    Load,
    Resume,
}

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

pub struct QueuedTarget {
    pub ticket_id: u64,
    pub session_id: String,
    pub instance_id: u64,
    pub generation: u64,
    pub invalid: bool,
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

    pub fn record_live(
        &self,
        record: &OpenRecord,
        probe: &dyn Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) -> bool {
        if self.dead || !process_alive {
            return false;
        }
        let state = probe(&record.session_id);
        state.exists
            && !state.closing
            && state.instance_id == record.instance_id
            && state.generation == record.session_generation
            && state.cwd.as_deref() == Some(record.snapshot_cwd.as_str())
    }
}
