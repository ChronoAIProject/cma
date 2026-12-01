use axum::http::Method;
use layer2_core::sandbox::agent_io::{
    AgentCommandStore, AgentCommandWorkerStore, AgentResponseStatus,
};
use layer2_core::sandbox::store::PageRequest;
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, InMemorySandboxStore, SandboxLifecycleCommand,
    SandboxLifecycleCommandResult, SandboxLifecycleCommandStore, SandboxStore,
};
use layer2_core::sandbox::{AgentStatus, Sandbox, SandboxStatus, AGENT_CONTEXT_ADMISSION_BOUND};
use layer2_core::SandboxId;
use serde_json::json;
use tower::ServiceExt;

use crate::rest::agents_tests::{conversation_fixture, insert_agent, request, seeded_agent};

const NOW: &str = "2026-09-05T00:02:00Z";
const LATER: &str = "2026-09-05T00:05:00Z";

#[tokio::test(start_paused = true)]
async fn context_creation_keeps_waiting_until_sandbox_is_active() {
    let (state, store) = conversation_fixture().await;
    let parent = admit_pause(&store, &SandboxId("sbx_route".into())).await;
    let creation = tokio::spawn(async move {
        state
            .context
            .create(
                &layer2_core::Caller {
                    subject: layer2_core::SubjectId("owner-a".into()),
                    authorization: layer2_core::Authorization::new([
                        layer2_core::Capability::UseOwnSandboxes,
                    ]),
                },
                Default::default(),
            )
            .await
    });
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(!creation.is_finished());
    publish_active_observation(&store, &parent).await;
    let agent = creation.await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Starting);
    assert_eq!(agent.sandbox_id, parent.id);
    assert_eq!(agent.workspace_id.as_str(), "wks_route");
}

#[tokio::test(start_paused = true)]
async fn pausing_input_keeps_its_durable_receipt_without_handler_dispatch() {
    for (path, body) in [
        (
            "/api/v1/agui/run",
            json!({"threadId": "agt_pausing_input", "messages": [{"role": "user", "content": "Queued input"}]}),
        ),
        (
            "/api/v1/responses",
            json!({"conversation": "agt_pausing_input", "input": "Queued input", "stream": true}),
        ),
    ] {
        let (state, store) = conversation_fixture().await;
        let agent = seeded_agent("agt_pausing_input", AgentStatus::Ready, 2, None);
        insert_agent(&store, agent.clone(), vec![]).await;
        let baseline = store.get_agent(&agent.id).await.unwrap();
        let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
        let sandbox = admit_pause(&store, &agent.sandbox_id).await;
        let state = super::command_test_support::compose(state, store.clone());
        let router = crate::agui::router(state.clone()).merge(crate::responses::router(state));

        let mut request = request(
            Method::POST,
            path,
            "owner-a",
            Some("during-pause"),
            Some(body),
        );
        super::command_test_support::authenticate(&mut request);
        let task = tokio::spawn(router.oneshot(request));
        let accepted = loop {
            let records = store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items;
            if let Some(record) = records.first() {
                break record.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            assert!(
                !task.is_finished(),
                "input during pause must remain admitted and awaiting a binding"
            );
        };
        assert_eq!(accepted.status, AgentResponseStatus::Queued);
        assert!(accepted.work.dispatch.is_none());
        assert!(!task.is_finished());
        task.abort();
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), baseline);
        assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), logs);

        publish_active_observation(&store, &sandbox).await;
        tokio::time::advance(AGENT_CONTEXT_ADMISSION_BOUND).await;
        tokio::task::yield_now().await;
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), baseline);
        assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), logs);
        assert_eq!(
            store
                .get_command(&accepted.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(accepted)
        );
    }
}

async fn admit_pause(store: &InMemorySandboxStore, id: &SandboxId) -> Sandbox {
    let active = store.get_sandbox(id).await.unwrap().unwrap();
    let outcome = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            id.clone(),
            active.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(receipt) = outcome else {
        panic!("expected pause admission for the idle fixture Sandbox");
    };
    assert_eq!(receipt.sandbox.status, SandboxStatus::Pausing);
    active
}

async fn publish_active_observation(store: &InMemorySandboxStore, before_pause: &Sandbox) {
    // Publish a settled observation to the handlers without running a worker.
    let current = store.get_sandbox(&before_pause.id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Pausing);
    let mut active = before_pause.clone();
    active.revision = current.revision + 1;
    active.updated_at = LATER.into();
    store.save_sandbox(current.revision, active).await.unwrap();
    let observed = store.get_sandbox(&before_pause.id).await.unwrap().unwrap();
    assert_eq!(observed.status, SandboxStatus::Active);
}
