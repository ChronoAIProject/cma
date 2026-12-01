use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use tower::ServiceExt;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_detail_reads_report_only_a_confirmed_missing_agent_sandbox() {
    assert_owner_detail_read_contract(AgentStatus::Deleted).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_detail_reads_report_only_a_confirmed_missing_agent_sandbox_for_paused_agent() {
    assert_owner_detail_read_contract(AgentStatus::Paused).await;
}

async fn assert_owner_detail_read_contract(orphan_status: AgentStatus) {
    let f = fixture::Fixture::readers(2, 3, true).await;
    let root = f
        .store
        .sandboxes
        .find_one(doc! {"_id":"sbx_list_0000"})
        .await
        .unwrap()
        .unwrap();
    for id in ["agt_list_0000", "agt_list_0001", "agt_list_0002"] {
        let document = f
            .store
            .agents
            .find_one(doc! {"_id":id})
            .await
            .unwrap()
            .unwrap();
        let mut agent = crate::store::agents::read_agent(&document).unwrap();
        agent.status = if id == "agt_list_0000" {
            orphan_status
        } else {
            AgentStatus::Deleted
        };
        agent.deleted_at = (agent.status == AgentStatus::Deleted).then_some(NOW.into());
        let mut events = vec![AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        }];
        if agent.status == AgentStatus::Paused {
            let conversation_id = "retained-conversation".to_owned();
            let runtime_generation = 1;
            agent.conversation.conversation_id = Some(conversation_id.clone());
            agent.conversation.runtime_generation = Some(runtime_generation);
            agent.ready_at = Some(NOW.into());
            agent.work.settle(agent.work.ready_at.clone());
            events.push(AgentLogKind::ConversationOpened {
                conversation_id,
                runtime_generation,
            });
        }
        agent.capabilities = layer2_core::RuntimeCapabilities::new([
            layer2_core::RuntimeCapability::Conversation,
            layer2_core::RuntimeCapability::Usage,
        ]);
        agent.conversation.last_seq = events.len() as u64;
        agent.validate_conversation().unwrap();
        f.store
            .agents
            .replace_one(
                doc! {"_id":id},
                crate::store::agents::agent_document(&agent).unwrap(),
            )
            .await
            .unwrap();
        let logs = events
            .into_iter()
            .enumerate()
            .map(|(index, kind)| {
                log_document(&AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq: index as u64 + 1,
                    appended_at: NOW.into(),
                    kind,
                })
                .unwrap()
            })
            .collect::<Vec<_>>();
        f.store.agent_log.insert_many(logs).await.unwrap();
    }
    let shared = f
        .store
        .resource_access_snapshot(&ResourceTarget::Agent {
            agent_id: AgentId("agt_list_0002".into()),
        })
        .await
        .unwrap();
    f.store
        .mutate_share(mutation(&shared, "retained-agent-grant", ShareMode::View))
        .await
        .unwrap();
    f.store
        .sandboxes
        .delete_many(doc! {"_id":{"$in":["sbx_list_0000","sbx_list_0002"]}})
        .await
        .unwrap();
    let app = f.app(true, true);
    for route in ["transcript", "transcript?limit=2", "reply-preview", "usage"] {
        let path = format!("/api/v1/agents/agt_list_0000/{route}");
        f.meter.take();
        let response = app
            .clone()
            .oneshot(
                Request::get(&path)
                    .header(
                        header::COOKIE,
                        format!("cma_session={}", identity::cookie(0)),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT, "{route}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["status"], 409);
        assert_eq!(body["code"], "agent_sandbox_missing");
        assert!(body["type"]
            .as_str()
            .unwrap()
            .ends_with("/agent-sandbox-missing"));
        assert_eq!(body["title"], "Agent Sandbox missing");
        assert_eq!(
            body["detail"],
            "This Agent’s Sandbox is missing, so these details are unavailable."
        );
        assert_eq!(body.as_object().unwrap().len(), 5, "{body}");
        let commands = f.meter.take().commands;
        assert!(
            commands.keys().all(|key| !key.starts_with("agent_log")),
            "{commands:?}"
        );

        let (status, foreign) = public::request_cookie(&app, &path, &identity::cookie(1)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{foreign}");
        assert_ne!(foreign["code"], "agent_sandbox_missing");
        let (status, unknown) =
            public::request(&app, &format!("/api/v1/agents/absent/{route}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");
        let (status, healthy) =
            public::request(&app, &format!("/api/v1/agents/agt_list_0001/{route}")).await;
        assert_eq!(status, StatusCode::OK, "{route} {healthy}");
        let (status, shared) =
            public::request(&app, &format!("/api/v1/agents/agt_list_0002/{route}")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{route} {shared}");
        assert_eq!(shared["code"], "resource_access_unavailable");
    }
    let (status, _detail) = public::request(&app, "/api/v1/agents/agt_list_0000").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _) = public::request_cookie(
        &app,
        "/api/v1/agents/agt_list_0000/reply-preview",
        "invalid-test-session",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    f.store
        .agents
        .update_one(
            doc! {"_id":"agt_list_0000"},
            doc! {"$set":{"record.capabilities":["conversation"]}},
        )
        .await
        .unwrap();
    let (status, no_usage) = public::request(&app, "/api/v1/agents/agt_list_0000/usage").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{no_usage}");
    assert_eq!(no_usage["code"], "resource_access_unavailable");
    f.store
        .worktrees
        .update_one(
            doc! {"_id":"wkt_list_0000"},
            doc! {"$set":{"agent_id":"agt_list_0001", "record.agent_id":"agt_list_0001"}},
        )
        .await
        .unwrap();
    let (_, inconsistent) = public::request(&app, "/api/v1/agents/agt_list_0000/transcript").await;
    assert_eq!(inconsistent["code"], "resource_access_unavailable");
    f.store
        .worktrees
        .update_one(
            doc! {"_id":"wkt_list_0000"},
            doc! {"$set":{"agent_id":"agt_list_0000", "record.agent_id":"agt_list_0000"}},
        )
        .await
        .unwrap();
    let mut malformed = root.clone();
    malformed.remove("record");
    f.store.sandboxes.insert_one(malformed).await.unwrap();
    let (status, unreadable_parent) =
        public::request(&app, "/api/v1/agents/agt_list_0000/transcript").await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{unreadable_parent}"
    );
    assert_eq!(unreadable_parent["code"], "resource_access_unavailable");
    f.store
        .sandboxes
        .replace_one(doc! {"_id":"sbx_list_0000"}, root)
        .await
        .unwrap();
    let (status, repaired) = public::request(&app, "/api/v1/agents/agt_list_0000/transcript").await;
    assert_eq!(status, StatusCode::OK, "{repaired}");
    f.close().await;
}
