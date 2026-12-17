mod auth;
mod codex_proc;
mod commands;
mod instructions;
mod jsonrpc;
mod mcp;
mod models;
mod open_completion;
mod permissions;
mod projection;
mod prompt;
mod session;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};

use crate::instructions::handle_agent_instructions;
use crate::jsonrpc::{parse_line, RpcError, RpcId, RpcMessage, RpcPeer};
use crate::open_completion::OpenKind;
use crate::prompt::{
    handle_cancel, handle_prompt, handle_steer, handle_stop_exact_turn, StopCoordinator,
};
use crate::session::{BridgeState, CodexFactory};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("cma-codex-acp {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let stop = StopCoordinator::from_env();
    let defer_empty_persist = std::env::var("CMA_DEFER_EMPTY_PERSIST").is_ok_and(|v| v == "true");
    run_stdio(
        tokio::io::stdin(),
        tokio::io::stdout(),
        stop,
        None,
        defer_empty_persist,
    )
    .await;
}

pub(crate) async fn run_stdio<R, W>(
    reader: R,
    writer: W,
    stop: Arc<StopCoordinator>,
    codex_factory: Option<CodexFactory>,
    defer_empty_persist: bool,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let tx = RpcPeer::spawn_line_writer(writer);
    let client = RpcPeer::new(tx);
    let eager_spawn = codex_factory.is_none();
    let state = BridgeState::new(client.clone(), stop, codex_factory, defer_empty_persist);
    if eager_spawn {
        state.start_eager_codex();
    }

    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        match parse_line(&line) {
            Ok(RpcMessage::Response { id, result, error }) => {
                client.resolve_response(id, result, error).await;
            }
            Ok(RpcMessage::Notification { method, params }) if method == "session/cancel" => {
                handle_cancel(&state, &params);
            }
            Ok(RpcMessage::Notification { method, params })
                if method == "cma/codex/stop-exact-turn" =>
            {
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_stop_exact_turn(&st, &params).await;
                });
            }
            Ok(RpcMessage::Notification { .. }) => {}
            Ok(RpcMessage::Request { id, method, params }) if method == "session/prompt" => {
                handle_prompt(Arc::clone(&state), id, params);
            }
            Ok(RpcMessage::Request { id, method, params }) => {
                if method == "initialize" {
                    state.mark_initialize_queued();
                }
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    dispatch_request(&st, id, &method, &params).await;
                });
            }
            Err(_) => {}
        }
    }
    state.flush_all_pending_persists().await;
    client.fail_all_pending("ACP stdin closed").await;
}

async fn dispatch_request(state: &Arc<BridgeState>, id: RpcId, method: &str, params: &Value) {
    let outcome: Result<Option<Value>, RpcError> = match method {
        "initialize" => state.handle_initialize(params).await.map(Some),
        "authenticate" => match state.require_codex().await {
            Ok(codex) => state
                .auth
                .authenticate(&state.client, &codex, params)
                .await
                .map(Some),
            Err(err) => Err(err),
        },
        "authentication/status" => match state.require_codex().await {
            Ok(codex) => state.auth.authentication_status(&codex).await.map(Some),
            Err(err) => Err(err),
        },
        "cma/codex/authenticate" => match state.require_codex().await {
            Ok(codex) => state
                .auth
                .cma_authenticate(&state.client, &codex)
                .await
                .map(Some),
            Err(err) => Err(err),
        },
        "session/new" => state.handle_session_new(params).await.map(Some),
        "session/load" => state
            .handle_session_load_or_resume(OpenKind::Load, params)
            .await
            .map(Some),
        "session/resume" => state
            .handle_session_load_or_resume(OpenKind::Resume, params)
            .await
            .map(Some),
        "session/close" => state.handle_session_close(params).await.map(Some),
        "session/list" => state.handle_session_list(params).await.map(Some),
        "session/set_model" => state.handle_set_model(params).await.map(Some),
        "session/set_config_option" => state.handle_set_config_option(params).await.map(Some),
        "session/set_mode" => state.handle_set_mode(params).await.map(Some),
        "cma/steer" => handle_steer(state, params).await.map(Some),
        "cma/agent-instructions" => handle_agent_instructions(state, params).await.map(Some),
        "cma/open-completion" => state
            .open_completion
            .handle_rpc(
                params,
                |sid| state.probe_session(sid),
                state.is_codex_alive(),
            )
            .map(Some),
        _ => Err(RpcError::method_not_found(method)),
    };

    reply(state, id, outcome);
}

fn reply(state: &BridgeState, id: RpcId, outcome: Result<Option<Value>, RpcError>) {
    match outcome {
        Ok(Some(result)) => state.client.send_response(id, result),
        Ok(None) => {}
        Err(error) => state.client.send_error(id, error),
    }
}
