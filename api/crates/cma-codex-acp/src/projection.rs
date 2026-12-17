#[path = "projection_history.rs"]
mod history;

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

#[cfg(test)]
pub use history::parse_unified_diff;
pub use history::{build_file_change_diffs, history_title_update, project_history_turns};
use history::{build_file_change_locations, file_change_title};

#[derive(Default)]
pub struct TurnProjectionState {
    streamed_agent_items: HashSet<String>,
    command_output_acc: HashMap<String, String>,
}

pub fn normalize_session_title(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(120).collect())
}

pub fn runtime_metadata_update(
    title: Option<&str>,
    working_directory: Option<&str>,
    description: Option<&str>,
    description_source: Option<&str>,
    description_input: Option<&str>,
    description_input_position: Option<&str>,
) -> Value {
    let mut meta = Map::new();
    if let Some(cwd) = working_directory {
        meta.insert("workingDirectory".into(), Value::String(cwd.to_owned()));
    }
    if let Some(desc) = description {
        meta.insert("description".into(), Value::String(desc.to_owned()));
    }
    if let Some(src) = description_source {
        meta.insert("descriptionSource".into(), Value::String(src.to_owned()));
    }
    if let Some(inp) = description_input {
        meta.insert("descriptionInput".into(), Value::String(inp.to_owned()));
    }
    if let Some(pos) = description_input_position {
        meta.insert(
            "descriptionInputPosition".into(),
            Value::String(pos.to_owned()),
        );
    }
    let mut update = Map::new();
    update.insert(
        "sessionUpdate".into(),
        Value::String("session_info_update".into()),
    );
    if let Some(t) = title {
        update.insert("title".into(), Value::String(t.to_owned()));
    }
    update.insert(
        "_meta".into(),
        json!({ "cma": { "runtimeMetadata": Value::Object(meta) } }),
    );
    Value::Object(update)
}

pub fn project_notification(
    method: &str,
    params: &Value,
    state: &mut TurnProjectionState,
) -> Vec<Value> {
    match method {
        "item/agentMessage/delta" => {
            let Some(delta) = params.get("delta").and_then(Value::as_str) else {
                return Vec::new();
            };
            if let Some(item_id) = params.get("itemId").and_then(Value::as_str) {
                state.streamed_agent_items.insert(item_id.to_owned());
            }
            vec![text_chunk("agent_message_chunk", delta)]
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => params
            .get("delta")
            .and_then(Value::as_str)
            .map(|d| vec![text_chunk("agent_thought_chunk", d)])
            .unwrap_or_default(),
        "item/reasoning/summaryPartAdded" => {
            if params
                .get("summaryIndex")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0
            {
                vec![text_chunk("agent_thought_chunk", "\n")]
            } else {
                Vec::new()
            }
        }
        "item/started" => params
            .get("item")
            .and_then(project_item_started)
            .into_iter()
            .collect(),
        "item/commandExecution/outputDelta" => {
            let Some(item_id) = params.get("itemId").and_then(Value::as_str) else {
                return Vec::new();
            };
            let delta = params.get("delta").and_then(Value::as_str).unwrap_or("");
            state
                .command_output_acc
                .entry(item_id.to_owned())
                .or_default()
                .push_str(delta);
            vec![tool_text_update(item_id, delta)]
        }
        "item/fileChange/outputDelta" => params
            .get("itemId")
            .and_then(Value::as_str)
            .map(|id| {
                let delta = params.get("delta").and_then(Value::as_str).unwrap_or("");
                vec![tool_text_update(id, delta)]
            })
            .unwrap_or_default(),
        "item/mcpToolCall/progress" => params
            .get("itemId")
            .and_then(Value::as_str)
            .map(|id| {
                let msg = params.get("message").and_then(Value::as_str).unwrap_or("");
                vec![tool_text_update(id, msg)]
            })
            .unwrap_or_default(),
        "item/completed" => params
            .get("item")
            .and_then(|item| project_item_completed(item, state))
            .into_iter()
            .collect(),
        "turn/plan/updated" => project_plan(params).into_iter().collect(),
        "thread/tokenUsage/updated" => project_usage(params).into_iter().collect(),
        "thread/name/updated" => {
            let name = params.get("threadName").and_then(Value::as_str);
            let mut update = Map::new();
            update.insert(
                "sessionUpdate".into(),
                Value::String("session_info_update".into()),
            );
            update.insert(
                "title".into(),
                name.map(|s| Value::String(s.to_owned()))
                    .unwrap_or(Value::Null),
            );
            let mut meta = Map::new();
            if let Some(desc) = name {
                meta.insert("description".into(), Value::String(desc.to_owned()));
            }
            meta.insert(
                "descriptionSource".into(),
                Value::String("provider_title".into()),
            );
            update.insert(
                "_meta".into(),
                json!({ "cma": { "runtimeMetadata": Value::Object(meta) } }),
            );
            vec![Value::Object(update)]
        }
        "thread/settings/updated" => params
            .pointer("/threadSettings/cwd")
            .and_then(Value::as_str)
            .map(|cwd| {
                vec![runtime_metadata_update(
                    None,
                    Some(cwd),
                    None,
                    None,
                    None,
                    None,
                )]
            })
            .unwrap_or_default(),
        "thread/goal/updated" => vec![json!({
            "sessionUpdate": "session_info_update",
            "_meta": { "goal": params.get("goal").cloned().unwrap_or(Value::Null) }
        })],
        "thread/goal/cleared" => vec![json!({
            "sessionUpdate": "session_info_update",
            "_meta": { "goal": Value::Null }
        })],
        _ => Vec::new(),
    }
}

pub(crate) fn text_chunk(update_kind: &str, text: &str) -> Value {
    json!({
        "sessionUpdate": update_kind,
        "content": { "type": "text", "text": text }
    })
}

fn tool_text_update(tool_call_id: &str, text: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": tool_call_id,
        "status": "in_progress",
        "content": [{ "type": "content", "content": { "type": "text", "text": text } }]
    })
}

pub(crate) fn project_item_started(item: &Value) -> Option<Value> {
    let id = item.get("id").and_then(Value::as_str)?;
    let kind = item.get("type").and_then(Value::as_str)?;
    match kind {
        "commandExecution" => {
            let command = item
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("Run command");
            Some(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": command,
                "kind": "execute", "status": "in_progress",
                "rawInput": {
                    "command": item.get("command").cloned().unwrap_or(Value::Null),
                    "cwd": item.get("cwd").cloned().unwrap_or(Value::Null)
                }
            }))
        }
        "fileChange" => {
            let diffs = build_file_change_diffs(item);
            let locations = build_file_change_locations(item);
            let mut obj = Map::new();
            obj.insert("sessionUpdate".into(), Value::String("tool_call".into()));
            obj.insert("toolCallId".into(), Value::String(id.to_owned()));
            obj.insert("title".into(), Value::String(file_change_title(item)));
            obj.insert("kind".into(), Value::String("edit".into()));
            obj.insert("status".into(), Value::String("in_progress".into()));
            if !diffs.is_empty() {
                obj.insert("content".into(), Value::Array(diffs));
            }
            if !locations.is_empty() {
                obj.insert("locations".into(), Value::Array(locations));
            }
            if let Some(changes) = item.get("changes") {
                obj.insert("rawInput".into(), changes.clone());
            }
            Some(Value::Object(obj))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("");
            let title = if server.is_empty() {
                tool.to_owned()
            } else {
                format!("{server}: {tool}")
            };
            Some(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": title,
                "kind": "other", "status": "in_progress",
                "rawInput": {
                    "server": server, "tool": tool,
                    "arguments": item.get("arguments").cloned().unwrap_or_else(|| json!({}))
                }
            }))
        }
        "webSearch" => {
            let query = item
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("Web search");
            Some(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": query,
                "kind": "search", "status": "in_progress", "rawInput": { "query": query }
            }))
        }
        "imageView" => {
            let path = item
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("View image");
            Some(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": path,
                "kind": "read", "status": "in_progress", "rawInput": { "path": path }
            }))
        }
        "collabAgentToolCall" | "dynamicToolCall" => {
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or(kind);
            Some(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": tool,
                "kind": "other", "status": "in_progress", "rawInput": item
            }))
        }
        _ => None,
    }
}

pub(crate) fn project_item_completed(
    item: &Value,
    state: &mut TurnProjectionState,
) -> Option<Value> {
    let id = item.get("id").and_then(Value::as_str)?;
    let kind = item.get("type").and_then(Value::as_str)?;
    match kind {
        "agentMessage" => {
            if state.streamed_agent_items.remove(id) {
                return None;
            }
            let text = item.get("text").and_then(Value::as_str).unwrap_or("");
            (!text.is_empty()).then(|| text_chunk("agent_message_chunk", text))
        }
        "commandExecution" => {
            let acc = state.command_output_acc.remove(id).unwrap_or_default();
            let formatted = item
                .get("aggregatedOutput")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(acc);
            let status = match item.get("status").and_then(Value::as_str) {
                Some("failed" | "declined") => "failed",
                _ => "completed",
            };
            let mut raw_output = Map::new();
            raw_output.insert("formatted_output".into(), Value::String(formatted));
            if let Some(code) = item.get("exitCode").and_then(Value::as_i64) {
                raw_output.insert("exit_code".into(), json!(code));
            }
            Some(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id, "kind": "execute",
                "status": status, "rawOutput": Value::Object(raw_output)
            }))
        }
        "fileChange" => {
            let status = match item.get("status").and_then(Value::as_str) {
                Some("failed" | "declined") => "failed",
                _ => "completed",
            };
            let diffs = build_file_change_diffs(item);
            let mut obj = Map::new();
            obj.insert(
                "sessionUpdate".into(),
                Value::String("tool_call_update".into()),
            );
            obj.insert("toolCallId".into(), Value::String(id.to_owned()));
            obj.insert("kind".into(), Value::String("edit".into()));
            obj.insert("status".into(), Value::String(status.into()));
            if !diffs.is_empty() {
                obj.insert("content".into(), Value::Array(diffs));
            }
            obj.insert("rawOutput".into(), item.clone());
            Some(Value::Object(obj))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("");
            let error_val = item.get("error").cloned().unwrap_or(Value::Null);
            let result_val = item.get("result").cloned().unwrap_or(Value::Null);
            let is_failed = item.get("status").and_then(Value::as_str) == Some("failed")
                || !error_val.is_null()
                || result_val.get("isError").and_then(Value::as_bool) == Some(true);
            Some(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id,
                "status": if is_failed { "failed" } else { "completed" },
                "rawInput": {
                    "server": server, "tool": tool,
                    "arguments": item.get("arguments").cloned().unwrap_or_else(|| json!({}))
                },
                "rawOutput": { "result": result_val, "error": error_val }
            }))
        }
        "webSearch" | "imageView" | "collabAgentToolCall" | "dynamicToolCall" => {
            let status = match item.get("status").and_then(Value::as_str) {
                Some("failed" | "declined") => "failed",
                _ => "completed",
            };
            Some(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id,
                "status": status, "rawOutput": item
            }))
        }
        _ => None,
    }
}

fn project_plan(params: &Value) -> Option<Value> {
    let steps = params.get("plan").and_then(Value::as_array)?;
    let entries: Vec<Value> = steps
        .iter()
        .filter_map(|step| {
            let content = step.get("step").and_then(Value::as_str)?;
            let normalized = match step.get("status").and_then(Value::as_str) {
                Some("inProgress" | "in_progress") => "in_progress",
                Some("completed") => "completed",
                _ => "pending",
            };
            Some(json!({ "content": content, "status": normalized, "priority": "medium" }))
        })
        .collect();
    Some(json!({ "sessionUpdate": "plan", "entries": entries }))
}

pub fn project_usage(params: &Value) -> Option<Value> {
    let turn_id = params
        .get("turnId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let usage = params.get("tokenUsage")?;
    let (total, last) = (usage.get("total")?, usage.get("last")?);
    let t_in = total.get("inputTokens")?.as_u64()?;
    let t_out = total.get("outputTokens")?.as_u64()?;
    let t_total = total
        .get("totalTokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let l_in = last.get("inputTokens")?.as_u64()?;
    let l_out = last.get("outputTokens")?.as_u64()?;
    let l_total = last.get("totalTokens")?.as_u64()?;
    let context_window = usage
        .get("modelContextWindow")
        .and_then(Value::as_u64)
        .filter(|&n| n > 0);
    let counters_reset = t_in == 0 && t_out == 0 && t_total > 0;
    Some(json!({
        "sessionUpdate": "usage_update",
        "used": l_total,
        "size": context_window.unwrap_or(0),
        "_meta": {
            "cma": {
                "usageSnapshot": {
                    "turnId": turn_id, "inputTokens": t_in, "outputTokens": t_out,
                    "lastInputTokens": l_in, "lastOutputTokens": l_out,
                    "contextUsed": l_total, "contextWindow": context_window,
                    "countersReset": counters_reset
                }
            }
        }
    }))
}
