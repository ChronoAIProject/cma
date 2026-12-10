use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::jsonrpc::RpcError;
use crate::mcp::build_session_config;
use crate::session::BridgeState;

const MAX_SYSTEM_PROMPT_BYTES: usize = 32_768;

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn read_agents_md_hash() -> Option<String> {
    let home = env::var_os("CODEX_HOME")?;
    let path = PathBuf::from(home).join("AGENTS.md");
    fs::read(path).ok().map(|b| sha256_hex(&b))
}

pub fn write_atomic_private(home: &Path, target: &Path, content: &[u8]) -> Result<(), RpcError> {
    let temp = home.join(format!(".cma-instructions-{}", Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, target)?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&temp);
        return Err(RpcError::internal_error(format!(
            "Failed to write Agent instructions: {err}"
        )));
    }
    Ok(())
}

pub async fn handle_agent_instructions(
    state: &Arc<BridgeState>,
    params: &Value,
) -> Result<Value, RpcError> {
    let action = params.get("action").and_then(Value::as_str);
    if action == Some("support") {
        return Ok(json!({ "supported": true, "version": 1 }));
    }
    if action != Some("apply") {
        return Err(RpcError::invalid_params(
            "Unsupported agent-instructions action",
        ));
    }
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("Missing sessionId"))?;
    let system_prompt = params
        .get("systemPrompt")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= MAX_SYSTEM_PROMPT_BYTES && !s.contains('\0'))
        .ok_or_else(|| RpcError::invalid_params("Invalid systemPrompt"))?;

    let _exclusive = state
        .open_completion
        .exclusive(Some(session_id), |sid| state.probe_session(sid))
        .await?;

    apply_instructions_inner(state, session_id, system_prompt).await
}

async fn apply_instructions_inner(
    state: &Arc<BridgeState>,
    session_id: &str,
    system_prompt: &str,
) -> Result<Value, RpcError> {
    let (mcp_servers, current_cwd, additional_dirs, existing_hash, collaboration_mode, mode) = {
        state.ensure_session_accessible(session_id)?;
        let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get(session_id)
            .ok_or_else(|| RpcError::session_not_found(session_id))?;
        let mcp = session.instruction_mcp_servers.clone().ok_or_else(|| {
            RpcError::invalid_request("Reload the Agent session before updating instructions")
        })?;
        (
            mcp,
            session.cwd.clone(),
            session.additional_directories.clone(),
            session.instruction_hash.clone(),
            session.collaboration_mode.clone(),
            session.mode,
        )
    };

    let home_str = env::var("CODEX_HOME")
        .ok()
        .filter(|h| !h.is_empty() && Path::new(h).is_absolute())
        .ok_or_else(|| RpcError::invalid_request("Agent home unavailable"))?;
    let home = PathBuf::from(&home_str);
    let file = home.join("AGENTS.md");
    let desired = sha256_hex(system_prompt.as_bytes());

    let current_on_disk = match fs::read(&file) {
        Ok(bytes) => Some(sha256_hex(&bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(RpcError::internal_error(format!(
                "Could not read AGENTS.md: {err}"
            )))
        }
    };

    if current_on_disk.as_deref() == Some(desired.as_str())
        && existing_hash.as_deref() == Some(desired.as_str())
    {
        return Ok(json!({
            "applied": true,
            "sha256": desired,
            "sessionId": session_id
        }));
    }

    if state.prompts.has_active(session_id) || state.is_session_closing(session_id) {
        return Err(RpcError::invalid_request(
            "Wait for the current turn to finish before updating instructions",
        ));
    }

    let codex = state.require_codex().await?;
    state.mark_refreshing(session_id, true);
    state.begin_close_fence(session_id);
    state.open_completion.retire(session_id);

    let outcome = async {
        let snapshot = codex
            .send_request(
                "thread/read",
                json!({ "threadId": session_id, "includeTurns": false }),
            )
            .await?;
        let status_type = snapshot
            .pointer("/thread/status/type")
            .and_then(Value::as_str);
        if status_type != Some("idle") {
            return Err(RpcError::invalid_request(
                "Wait for the native Agent to become idle before updating instructions",
            ));
        }

        write_atomic_private(&home, &file, system_prompt.as_bytes())?;

        // Only the settled native thread is unsubscribed. The bridge process,
        // Agent home and persisted thread identity remain exactly the same.
        let _ = codex
            .send_request("thread/unsubscribe", json!({ "threadId": session_id }))
            .await;

        let resume_cwd = snapshot
            .pointer("/thread/cwd")
            .and_then(Value::as_str)
            .unwrap_or(&current_cwd)
            .to_owned();
        let config = build_session_config(additional_dirs.as_ref(), &mcp_servers)?;
        let resumed = codex
            .send_request(
                "thread/resume",
                json!({
                    "threadId": session_id,
                    "cwd": resume_cwd,
                    "config": config,
                    "approvalPolicy": mode.approval_policy(),
                    "sandbox": mode.sandbox_mode(),
                    "persistExtendedHistory": true
                }),
            )
            .await?;
        let resumed_id = resumed
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .unwrap_or(session_id);
        if resumed_id != session_id {
            return Err(RpcError::internal_error(
                "Instruction update changed thread identity",
            ));
        }
        let final_cwd = resumed
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or(&resume_cwd)
            .to_owned();
        {
            let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(session) = sessions.get_mut(session_id) {
                session.cwd = final_cwd;
                session.instruction_hash = Some(desired.clone());
                session.collaboration_mode = collaboration_mode;
            }
        }
        Ok(json!({
            "applied": true,
            "sha256": desired,
            "sessionId": session_id
        }))
    }
    .await;

    state.mark_refreshing(session_id, false);
    state.end_close_fence(session_id);
    outcome
}
