use super::*;
use crate::{
    auth::test_resources, projections::UnavailableSandboxResources, sandbox::LiveAgentRegistry,
};
use layer1_public::{
    agent_page::AgentPageOrigin,
    rest::{agent_router, AgentRoutesState},
};
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    store::{AgentStore, SandboxStore, WorkspaceStore, WorktreeStore},
    Agent, AgentReadService, AgentService, AgentStatus,
};

async fn seed_agent(store: &InMemorySandboxStore, status: AgentStatus) -> Agent {
    let id = format!("agt_{}", uuid::Uuid::new_v4().simple());
    let worktree = format!("worktree-{id}");
    store
        .create_worktree(test_resources::worktree(
            &worktree,
            "workspace",
            "sandbox",
            &id,
            ACTOR,
        ))
        .await
        .unwrap();
    let agent = test_resources::agent(&id, &worktree, "workspace", "sandbox", ACTOR, status);
    store.create_agent(agent.clone()).await.unwrap();
    agent
}

async fn delete(app: &Router, agent: &Agent) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/agents/{}", agent.id))
                .header(header::AUTHORIZATION, "Bearer api-fixture")
                .header("idempotency-key", uuid::Uuid::new_v4().to_string())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable MongoDB"]
async fn agent_delete_admission_and_refusal_appear_in_activity_summary() {
    let (client, name) = database().await;
    let resources = Arc::new(InMemorySandboxStore::default());
    resources
        .create_sandbox(test_resources::sandbox("sandbox", ACTOR))
        .await
        .unwrap();
    resources
        .create_workspace(test_resources::workspace("workspace", "sandbox", ACTOR))
        .await
        .unwrap();
    let stopped = seed_agent(&resources, AgentStatus::Stopped).await;
    let ready = seed_agent(&resources, AgentStatus::Ready).await;

    let runtimes = Arc::new(LiveAgentRegistry::default());
    let routes = agent_router(AgentRoutesState::new(
        AgentPageOrigin::new("https://example.test").unwrap(),
        AgentService::new(
            resources.clone(),
            Arc::new(InMemoryProfileStore::default()),
            runtimes.clone(),
            Default::default(),
        ),
        AgentReadService::new(resources.clone(), Arc::new(UnavailableSandboxResources)),
        AgentOperationService::new(resources.clone(), runtimes),
        Arc::new(
            MongoOperationStore::open_for_test(&client, &name)
                .await
                .unwrap(),
        ),
    ));
    let app = fixture(&client, &name, routes).await;

    let accepted = delete(&app, &stopped).await;
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    let refused = delete(&app, &ready).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let scheduled = resources.get_agent(&stopped.id).await.unwrap().unwrap();
    // A successful request schedules cleanup. The worker owns the terminal state.
    assert_eq!(scheduled.status, AgentStatus::Deleting);
    let lease = scheduled.operation_lease().expect("Delete Agent custody");
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(
        resources.get_agent(&ready.id).await.unwrap(),
        Some(ready.clone())
    );

    let path = format!("{ACTIVITY_PATH}?view=summary&action=delete");
    let (status, _, page) = request(&app, "GET", &path, true, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let rows = page["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (response, agent, outcome) in [
        (accepted, stopped, "succeeded"),
        (refused, ready, "refused"),
    ] {
        let request_id = response.headers()["x-request-id"].to_str().unwrap();
        let row = rows
            .iter()
            .find(|row| row["request_id"] == request_id)
            .expect("delete request has a matching Activity row");
        assert_eq!(row["actor"], ACTOR);
        assert_eq!(row["action"], "delete");
        assert_eq!(row["channel"], "api");
        assert_eq!(row["method"], "DELETE");
        assert_eq!(row["route"], "/api/v1/agents/{id}");
        assert_eq!(
            row["target"],
            json!({"kind":"resource","id":agent.id.as_str()})
        );
        assert_eq!(row["outcome"]["status"], outcome);
        assert_eq!(row["http_status"], response.status().as_u16());
    }
    client.database(&name).drop().await.unwrap();
}
