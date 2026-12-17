use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use url::Url;

use crate::codex_proc::CodexProc;
use crate::jsonrpc::RpcError;

const MAX_CATALOG_BYTES: usize = 1024 * 1024;
const MAX_CATALOG_ENTRIES: usize = 1000;
const CATALOG_TIMEOUT: Duration = Duration::from_secs(5);
const MANAGED_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningEffortOption {
    pub reasoning_effort: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub default_reasoning_effort: Option<String>,
    #[serde(default)]
    pub supported_reasoning_efforts: Vec<ReasoningEffortOption>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
}

impl ModelInfo {
    pub fn synthetic_managed(id: &str, description: &str) -> Self {
        Self {
            id: id.to_owned(),
            model: id.to_owned(),
            display_name: id.to_owned(),
            description: description.to_owned(),
            is_default: false,
            default_reasoning_effort: Some("high".into()),
            supported_reasoning_efforts: MANAGED_EFFORTS
                .iter()
                .map(|effort| ReasoningEffortOption {
                    reasoning_effort: (*effort).to_owned(),
                    description: (*effort).to_owned(),
                })
                .collect(),
            input_modalities: vec!["text".into(), "image".into()],
        }
    }

    pub fn supports_effort(&self, effort: &str) -> bool {
        self.supported_reasoning_efforts
            .iter()
            .any(|opt| opt.reasoning_effort == effort)
    }

    pub fn default_effort(&self) -> String {
        self.default_reasoning_effort
            .clone()
            .or_else(|| {
                self.supported_reasoning_efforts
                    .first()
                    .map(|e| e.reasoning_effort.clone())
            })
            .unwrap_or_else(|| "medium".into())
    }
}

pub fn parse_model_id(raw: &str) -> (&str, Option<&str>) {
    if let Some(open) = raw.rfind('[') {
        if raw.ends_with(']') && open > 0 {
            let model = &raw[..open];
            let effort = &raw[open + 1..raw.len() - 1];
            if !effort.is_empty() {
                return (model, Some(effort));
            }
        }
    }
    (raw, None)
}

pub fn is_valid_managed_alias(name: &str) -> bool {
    if name.is_empty() || name.len() > 256 {
        return false;
    }
    if name == "codex-auto-review" {
        return true;
    }
    let Some(rest) = name.strip_prefix("gpt-") else {
        return false;
    };
    let mut bytes = rest.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_digit()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub async fn fetch_model_list(codex: &CodexProc) -> Result<Vec<ModelInfo>, RpcError> {
    let mut models = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..16 {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let resp = codex.send_request("model/list", params).await?;
        if let Some(entries) = resp.get("data").and_then(Value::as_array) {
            for entry in entries {
                if let Ok(model) = serde_json::from_value::<ModelInfo>(entry.clone()) {
                    models.push(model);
                }
            }
        }
        let next = resp
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if next.is_none() || next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(models)
}

pub fn apply_configured_managed_model(models: &mut Vec<ModelInfo>, cfg_read: Option<&Value>) {
    let Some(cfg) = cfg_read.and_then(|r| r.get("config")) else {
        return;
    };
    let provider = cfg.get("model_provider").and_then(Value::as_str);
    let configured_model = cfg.get("model").and_then(Value::as_str);
    if provider == Some("cma")
        && configured_model == Some("gpt-6")
        && !models.iter().any(|m| m.id == "gpt-6")
    {
        models.push(ModelInfo::synthetic_managed(
            "gpt-6",
            "Configured CMA managed model",
        ));
    }
}

pub async fn fetch_available_models(codex: &CodexProc) -> Result<Vec<ModelInfo>, RpcError> {
    let mut models = fetch_model_list(codex).await?;
    let read = codex
        .send_request("config/read", json!({ "includeLayers": false }))
        .await
        .ok();
    apply_configured_managed_model(&mut models, read.as_ref());
    Ok(models)
}

pub async fn fetch_managed_model(codex: &CodexProc, requested: &str) -> Option<ModelInfo> {
    if !is_valid_managed_alias(requested) {
        return None;
    }
    let read = codex
        .send_request("config/read", json!({ "includeLayers": false }))
        .await
        .ok()?;
    let cfg = read.get("config")?;
    if cfg.get("model_provider").and_then(Value::as_str) != Some("cma") {
        return None;
    }
    let base_url = cfg.pointer("/model_providers/cma/base_url")?.as_str()?;
    fetch_managed_model_from_url(base_url, requested).await
}

pub async fn fetch_managed_model_from_url(base_url: &str, requested: &str) -> Option<ModelInfo> {
    if !is_valid_managed_alias(requested) {
        return None;
    }
    let url = Url::parse(base_url).ok()?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let port = url.port_or_known_default()?;
    let path = format!("{}/models", url.path().trim_end_matches('/'));
    let body = tokio::time::timeout(CATALOG_TIMEOUT, http_get_loopback(port, &path))
        .await
        .ok()??;
    let catalogue: Value = serde_json::from_slice(&body).ok()?;
    let entries = catalogue
        .as_array()
        .or_else(|| catalogue.get("data").and_then(Value::as_array))
        .or_else(|| catalogue.get("models").and_then(Value::as_array))?;
    if entries.len() > MAX_CATALOG_ENTRIES {
        return None;
    }
    let found = entries
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str) == Some(requested));
    if !found {
        return None;
    }
    Some(ModelInfo::synthetic_managed(
        requested,
        "Chrono LLM managed model",
    ))
}

async fn http_get_loopback(port: u16, path: &str) -> Option<Vec<u8>> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: chrono-bot/1.0\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.ok()?;
    stream.flush().await.ok()?;

    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let max_total = MAX_CATALOG_BYTES + 16384;
    loop {
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > max_total {
            return None;
        }
    }

    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..header_end]).ok()?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next()?;
    let status_code = status_line.split_whitespace().nth(1)?;
    if status_code != "200" {
        return None;
    }

    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let body_raw = &raw[header_end + 4..];
    let body = if is_chunked {
        decode_chunked(body_raw, MAX_CATALOG_BYTES)?
    } else {
        if body_raw.len() > MAX_CATALOG_BYTES {
            return None;
        }
        body_raw.to_vec()
    };
    Some(body)
}

fn decode_chunked(mut input: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let crlf = input.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&input[..crlf]).ok()?.trim();
        let hex_part = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(hex_part, 16).ok()?;
        input = &input[crlf + 2..];
        if size == 0 {
            return Some(out);
        }
        if size > limit.saturating_sub(out.len()) || input.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&input[..size]);
        if &input[size..size + 2] != b"\r\n" {
            return None;
        }
        input = &input[size + 2..];
    }
}

pub fn build_models_state(
    models: &[ModelInfo],
    current_model: &str,
    current_effort: &str,
) -> Value {
    let mut available = Vec::new();
    for model in models {
        if model.supported_reasoning_efforts.is_empty() {
            available.push(json!({
                "modelId": model.id,
                "name": if model.display_name.is_empty() { &model.id } else { &model.display_name },
                "description": model.description
            }));
        } else {
            for opt in &model.supported_reasoning_efforts {
                let id = format!("{}[{}]", model.id, opt.reasoning_effort);
                let name = if model.display_name.is_empty() {
                    format!("{} ({})", model.id, opt.reasoning_effort)
                } else {
                    format!("{} ({})", model.display_name, opt.reasoning_effort)
                };
                available.push(json!({
                    "modelId": id,
                    "name": name,
                    "description": model.description
                }));
            }
        }
    }
    json!({
        "currentModelId": format!("{current_model}[{current_effort}]"),
        "availableModels": available
    })
}

pub fn build_config_options(
    models: &[ModelInfo],
    current_model: &str,
    current_effort: &str,
) -> Value {
    let model_options: Vec<Value> = models
        .iter()
        .map(|m| {
            json!({
                "value": m.id,
                "name": if m.display_name.is_empty() { &m.id } else { &m.display_name },
                "description": m.description
            })
        })
        .collect();

    let effort_options: Vec<Value> = models
        .iter()
        .find(|m| m.id == current_model)
        .filter(|m| !m.supported_reasoning_efforts.is_empty())
        .map(|m| {
            m.supported_reasoning_efforts
                .iter()
                .map(|opt| {
                    json!({
                        "value": opt.reasoning_effort,
                        "name": opt.reasoning_effort,
                        "description": opt.description
                    })
                })
                .collect()
        })
        .unwrap_or_else(|| {
            MANAGED_EFFORTS
                .iter()
                .map(|effort| json!({ "value": effort, "name": effort }))
                .collect()
        });

    json!([
        {
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": current_model,
            "options": model_options
        },
        {
            "id": "reasoning_effort",
            "name": "Reasoning Effort",
            "category": "thought_level",
            "type": "select",
            "currentValue": current_effort,
            "options": effort_options
        }
    ])
}

pub async fn resolve_selected_model(
    codex: &CodexProc,
    requested_model_id: &str,
    current_effort: &str,
) -> Result<(String, String, Vec<ModelInfo>), RpcError> {
    let (model_name, requested_effort) = parse_model_id(requested_model_id);
    let mut models = fetch_available_models(codex).await?;
    let existing = models.iter().find(|m| m.id == model_name).cloned();
    let model = match existing {
        Some(m) => m,
        None => match fetch_managed_model(codex, model_name).await {
            Some(m) => {
                models.push(m.clone());
                m
            }
            None => {
                return Err(RpcError::internal_error(format!(
                    "Unknown model {requested_model_id}"
                )));
            }
        },
    };

    let effort = match requested_effort {
        Some(effort) => {
            if !model.supported_reasoning_efforts.is_empty() && !model.supports_effort(effort) {
                return Err(RpcError::invalid_params(format!(
                    "Unsupported reasoning effort {effort} for {model_name}"
                )));
            }
            effort.to_owned()
        }
        None => {
            if model.supports_effort(current_effort) {
                current_effort.to_owned()
            } else {
                model.default_effort()
            }
        }
    };

    Ok((model.id, effort, models))
}
