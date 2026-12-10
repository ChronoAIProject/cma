use serde_json::{json, Value};

use crate::codex_proc::CodexProc;
use crate::jsonrpc::{RpcError, RpcPeer};

#[derive(Debug, Clone)]
pub struct SkillDescriptor {
    pub name: String,
    pub path: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashAction {
    NotACommand,
    Completed,
    TogglePlan,
    StartGoalTurn(String),
    StartReview { instructions: Option<String> },
}

pub fn build_available_commands(skills: &[SkillDescriptor], account_type: Option<&str>) -> Value {
    let mut commands = vec![
        json!({ "name": "goal", "description": "Set, pause, resume, or clear the session goal" }),
        json!({ "name": "plan", "description": "Toggle plan collaboration mode" }),
        json!({ "name": "status", "description": "Show current session model, mode, and usage status" }),
        json!({ "name": "compact", "description": "Compact conversation history" }),
        json!({ "name": "review", "description": "Review code changes in the workspace" }),
        json!({ "name": "skills", "description": "List and refresh available agent skills" }),
        json!({ "name": "mcp", "description": "List configured MCP server statuses" }),
    ];
    if account_type == Some("chatgpt") {
        commands
            .push(json!({ "name": "logout", "description": "Sign out of the ChatGPT account" }));
    }
    for skill in skills {
        commands.push(json!({
            "name": format!("${}", skill.name),
            "description": skill.description
        }));
    }
    Value::Array(commands)
}

pub async fn fetch_enabled_skills(
    codex: &CodexProc,
    cwd: &str,
    force_reload: bool,
) -> Result<Vec<SkillDescriptor>, RpcError> {
    let resp = codex
        .send_request(
            "skills/list",
            json!({ "cwds": [cwd], "forceReload": force_reload }),
        )
        .await?;
    let entries = resp
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::internal_error("skills/list response missing data"))?;
    let mut result = Vec::new();
    for entry in entries {
        let Some(skills) = entry.get("skills").and_then(Value::as_array) else {
            continue;
        };
        for skill in skills {
            if skill.get("enabled").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            let Some(name) = skill.get("name").and_then(Value::as_str) else {
                continue;
            };
            let path = skill
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let description = skill
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            result.push(SkillDescriptor {
                name: name.to_owned(),
                path,
                description,
            });
        }
    }
    Ok(result)
}

pub async fn publish_available_commands(
    codex: &CodexProc,
    client: &RpcPeer,
    session_id: &str,
    cwd: &str,
    account_type: Option<&str>,
    force_reload: bool,
    is_current: impl Fn() -> bool,
) {
    if !is_current() {
        return;
    }
    let skills = fetch_enabled_skills(codex, cwd, force_reload)
        .await
        .unwrap_or_default();
    if !is_current() {
        return;
    }
    let available = build_available_commands(&skills, account_type);
    let _ = client.send_notification(
        "session/update",
        json!({
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": available
            }
        }),
    );
}

pub fn extract_skill_inputs(text: &str, skills: &[SkillDescriptor]) -> Vec<Value> {
    let mut inputs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for token in text.split_whitespace() {
        let Some(rest) = token.strip_prefix('$') else {
            continue;
        };
        let clean =
            rest.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        if clean.is_empty() || !seen.insert(clean.to_owned()) {
            continue;
        }
        if let Some(skill) = skills.iter().find(|s| s.name == clean) {
            inputs.push(json!({
                "type": "skill",
                "name": skill.name,
                "path": skill.path
            }));
        }
    }
    inputs
}

fn emit_agent_text(client: &RpcPeer, session_id: &str, text: &str) {
    let _ = client.send_notification(
        "session/update",
        json!({
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text }
            }
        }),
    );
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_slash_command(
    codex: &CodexProc,
    client: &RpcPeer,
    session_id: &str,
    cwd: &str,
    model: &str,
    effort: &str,
    mode_id: &str,
    account_type: Option<&str>,
    prompt_text: &str,
) -> Result<SlashAction, RpcError> {
    let trimmed = prompt_text.trim();
    if !trimmed.starts_with('/') {
        return Ok(SlashAction::NotACommand);
    }
    let (cmd, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (trimmed, ""),
    };
    match cmd {
        "/status" => {
            let account = codex
                .send_request("account/read", json!({ "refreshToken": false }))
                .await
                .ok();
            let limits = codex
                .send_request("account/rateLimits/read", json!({}))
                .await
                .ok();
            let auth_desc = account
                .as_ref()
                .and_then(|a| a.pointer("/account/type"))
                .and_then(Value::as_str)
                .unwrap_or("configured");
            let mut summary = format!(
                "**Model:** `{model}` (reasoning: `{effort}`)\n**Mode:** `{mode_id}`\n**Working directory:** `{cwd}`\n**Account:** `{auth_desc}`"
            );
            if let Some(lim) = limits.and_then(|v| v.get("rateLimits").cloned()) {
                if !lim.is_null() {
                    summary.push_str("\n**Rate limits:** available");
                }
            }
            emit_agent_text(client, session_id, &summary);
            Ok(SlashAction::Completed)
        }
        "/plan" => {
            emit_agent_text(client, session_id, "Toggled plan collaboration mode.");
            Ok(SlashAction::TogglePlan)
        }
        "/skills" => {
            let skills = fetch_enabled_skills(codex, cwd, true)
                .await
                .unwrap_or_default();
            let available = build_available_commands(&skills, account_type);
            let _ = client.send_notification(
                "session/update",
                json!({
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "available_commands_update",
                        "availableCommands": available
                    }
                }),
            );
            let listing = if skills.is_empty() {
                "No skills are currently enabled.".to_owned()
            } else {
                skills
                    .iter()
                    .map(|s| format!("- `${}`: {}", s.name, s.description))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            emit_agent_text(client, session_id, &listing);
            Ok(SlashAction::Completed)
        }
        "/mcp" => {
            let status = codex
                .send_request("mcpServerStatus/list", json!({}))
                .await
                .unwrap_or_else(|_| json!({ "data": [] }));
            let servers = status
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let text = if servers.is_empty() {
                "No MCP servers configured.".to_owned()
            } else {
                servers
                    .iter()
                    .map(|s| {
                        let name = s.get("name").and_then(Value::as_str).unwrap_or("unknown");
                        let auth = s
                            .get("authStatus")
                            .and_then(Value::as_str)
                            .unwrap_or("ready");
                        format!("- `{name}` ({auth})")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            emit_agent_text(client, session_id, &text);
            Ok(SlashAction::Completed)
        }
        "/compact" => {
            codex
                .send_request("thread/compact/start", json!({ "threadId": session_id }))
                .await?;
            emit_agent_text(client, session_id, "Conversation compaction started.");
            Ok(SlashAction::Completed)
        }
        "/review" => Ok(SlashAction::StartReview {
            instructions: if rest.is_empty() {
                None
            } else {
                Some(rest.to_owned())
            },
        }),
        "/goal" => handle_goal_command(codex, client, session_id, rest).await,
        "/logout" if account_type == Some("chatgpt") => {
            let _ = codex.send_request("account/logout", json!({})).await;
            emit_agent_text(client, session_id, "Signed out.");
            Ok(SlashAction::Completed)
        }
        _ => Ok(SlashAction::NotACommand),
    }
}

async fn handle_goal_command(
    codex: &CodexProc,
    client: &RpcPeer,
    session_id: &str,
    rest: &str,
) -> Result<SlashAction, RpcError> {
    if rest.is_empty() {
        let current = codex
            .send_request("thread/goal/get", json!({ "threadId": session_id }))
            .await?;
        let text = match current.get("goal").filter(|g| !g.is_null()) {
            Some(goal) => {
                let obj = goal.get("objective").and_then(Value::as_str).unwrap_or("");
                let st = goal
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("active");
                format!("**Goal ({st}):** {obj}")
            }
            None => "No goal is currently set.".to_owned(),
        };
        emit_agent_text(client, session_id, &text);
        return Ok(SlashAction::Completed);
    }
    match rest {
        "clear" => {
            codex
                .send_request("thread/goal/clear", json!({ "threadId": session_id }))
                .await?;
            let _ = client.send_notification(
                "session/update",
                json!({
                    "sessionId": session_id,
                    "update": {
                        "sessionUpdate": "session_info_update",
                        "_meta": { "goal": Value::Null }
                    }
                }),
            );
            emit_agent_text(client, session_id, "Goal cleared.");
            Ok(SlashAction::Completed)
        }
        "pause" => {
            let resp = codex
                .send_request(
                    "thread/goal/set",
                    json!({ "threadId": session_id, "status": "paused" }),
                )
                .await?;
            if let Some(goal) = resp.get("goal") {
                let _ = client.send_notification(
                    "session/update",
                    json!({
                        "sessionId": session_id,
                        "update": {
                            "sessionUpdate": "session_info_update",
                            "_meta": { "goal": goal }
                        }
                    }),
                );
            }
            emit_agent_text(client, session_id, "Goal paused.");
            Ok(SlashAction::Completed)
        }
        "resume" => {
            let resp = codex
                .send_request(
                    "thread/goal/set",
                    json!({ "threadId": session_id, "status": "active" }),
                )
                .await?;
            if let Some(goal) = resp.get("goal") {
                let _ = client.send_notification(
                    "session/update",
                    json!({
                        "sessionId": session_id,
                        "update": {
                            "sessionUpdate": "session_info_update",
                            "_meta": { "goal": goal }
                        }
                    }),
                );
            }
            emit_agent_text(client, session_id, "Goal resumed.");
            Ok(SlashAction::Completed)
        }
        objective => {
            let resp = codex
                .send_request(
                    "thread/goal/set",
                    json!({
                        "threadId": session_id,
                        "objective": objective,
                        "status": "active"
                    }),
                )
                .await?;
            if let Some(goal) = resp.get("goal") {
                let _ = client.send_notification(
                    "session/update",
                    json!({
                        "sessionId": session_id,
                        "update": {
                            "sessionUpdate": "session_info_update",
                            "_meta": { "goal": goal }
                        }
                    }),
                );
            }
            Ok(SlashAction::StartGoalTurn(objective.to_owned()))
        }
    }
}
