use layer3_adapter::wire::WireOperation;

pub(crate) fn for_tag(tag: &str) -> Option<WireOperation> {
    Some(match tag {
        "browser" => WireOperation::Browser,
        "browser_control" => WireOperation::BrowserControl,
        "list_agent_files" => WireOperation::ListAgentFiles,
        "read_agent_file" => WireOperation::ReadAgentFile,
        "write_agent_file" => WireOperation::WriteAgentFile,
        "delete_agent_file" => WireOperation::DeleteAgentFile,
        "rename_agent_file" => WireOperation::RenameAgentFile,
        "upload_agent_attachment" => WireOperation::UploadAgentAttachment,
        "cache_skill_archive" => WireOperation::CacheSkillArchive,
        "runtime_status" => WireOperation::RuntimeStatus,
        "tool_proxy_status" => WireOperation::ToolProxyStatus,
        "resources" => WireOperation::Resources,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        middleware,
    };
    use tower::ServiceExt;

    use crate::{
        config::RuntimeConfig, control_auth, link, supervisor::Supervisor,
        writer_fence::SupervisorBoundary,
    };

    #[tokio::test]
    async fn v4_legacy_mutation_tags_are_refused_without_effects() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-retired-control-{}", uuid::Uuid::new_v4()));
        let config = RuntimeConfig::for_test(root.join("home"));
        let supervisor = Supervisor::new(config, SupervisorBoundary::default()).unwrap();
        let token = "1".repeat(64);
        let app = link::router(supervisor.clone()).layer(middleware::from_fn_with_state(
            control_auth::ControlAuth::from_token(token.clone()).unwrap(),
            control_auth::authenticate,
        ));
        for (tag, body) in [
            (
                "install",
                serde_json::json!({"t":"install","operation_id":"retired","commands":[]}),
            ),
            (
                "checkpoint",
                serde_json::json!({"t":"checkpoint","epoch":1,"exclusions":[]}),
            ),
            (
                "credential",
                serde_json::json!({"t":"credential","operation_id":"retired","value":"fixture"}),
            ),
        ] {
            assert_unknown(&app, &token, tag, body).await;
        }
        for tag in [
            "credential_for_receiver",
            "bootstrap_restore",
            "prepare_workspace",
            "recover_workspace_prepare",
            "workspace_setup",
            "workspace_removal_support",
            "reconcile_workspace_removal",
            "remove_workspace",
            "prepare_agent_resources",
            "add_worktree",
            "remove_worktree",
            "materialize_agent_home",
            "install_agent_skill",
            "remove_agent_home",
            "open_agent",
            "close_agent",
            "close_confirmed_agent_open",
            "prove_agent_process_closed",
            "fence_agent_restart",
            "capture_agent",
            "checkpoint_for_teardown",
            "resume_checkpoint_writers",
            "restore",
        ] {
            assert_unknown(&app, &token, tag, serde_json::json!({"t":tag})).await;
        }
        for (method, path) in [
            ("GET", "/runtime/checkpoints/test"),
            ("PUT", "/runtime/checkpoints/test"),
            ("POST", "/runtime/agents/agent-1/manager-ownership/legacy"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("x-cma-runtime-token", &token)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
        }
        assert_eq!(
            supervisor.phase().await,
            crate::supervisor::Phase::Provisioned
        );
        assert!(!root.join("home/project").exists());
        assert!(!root.join("home.checkpoints").exists());
        drop(app);
        drop(supervisor);
        std::fs::remove_dir_all(root).unwrap();
    }

    async fn assert_unknown(app: &axum::Router, token: &str, tag: &str, body: serde_json::Value) {
        let response = app
            .clone()
            .oneshot(
                Request::post("/runtime/control")
                    .header("x-cma-runtime-token", token)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{tag}");
        let bytes = to_bytes(response.into_body(), 65_536).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["code"], "unknown_frame", "{tag}");
    }
}
