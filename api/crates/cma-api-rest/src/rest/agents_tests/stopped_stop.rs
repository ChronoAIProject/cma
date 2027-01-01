use super::*;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::agent_io::store::{
    AgentControlResult, AgentControlStore, AgentControlTarget, AgentStopRequest, AgentWorkerStore,
    PageRequest, SandboxEventStore,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct StopRegistry {
    runtime_calls: AtomicUsize,
    local_fences: Mutex<Vec<(AgentId, u64)>>,
}

#[async_trait]
impl AgentRuntimeRegistry for StopRegistry {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        self.runtime_calls.fetch_add(1, Ordering::SeqCst);
        Err(AgentRuntimeError::NotFound)
    }

    async fn recover_missing_attachment(&self, _: &AgentRuntimeTarget) {
        self.runtime_calls.fetch_add(1, Ordering::SeqCst);
    }

    async fn request_reconnect(&self, _: &AgentRuntimeTarget) -> Result<(), AgentRuntimeError> {
        self.runtime_calls.fetch_add(1, Ordering::SeqCst);
        Err(AgentRuntimeError::NotFound)
    }

    async fn fence(&self, id: &AgentId, authority: u64) -> Result<(), AgentRuntimeError> {
        // Retiring a local interaction route is safe even after Stop settled.
        self.local_fences
            .lock()
            .unwrap()
            .push((id.clone(), authority));
        Ok(())
    }
}

#[tokio::test]
async fn stopped_stop_accepts_without_new_lifecycle_work_or_runtime_calls() {
    let registry = Arc::new(StopRegistry::default());
    let fixture = fixture_with_registry(registry.clone()).await;
    let store = &fixture.store;
    let agent = seeded_agent("agt_stopped", AgentStatus::Stopped, 3, None);
    insert_agent(
        store,
        agent.clone(),
        vec![AgentLogKind::Stopped {
            reason: "owner".into(),
        }],
    )
    .await;
    let stopped = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert!(stopped.operation_lease().is_none());
    assert!(stopped.work.is_settled());
    let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    assert_eq!(sandbox.status, SandboxStatus::Active);
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let history = store.agent_log(&agent.id, 0, 10).await.unwrap();
    assert_eq!(history.len(), 3);
    let events = store
        .sandbox_events(&agent.sandbox_id, 0, 10)
        .await
        .unwrap();

    // A new intent must take the store's Existing path with the original
    // revision, even with a different request timestamp.
    assert_eq!(
        store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&stopped),
                reason: AgentStopReason::Owner,
                requested_at: layer2_core::now_rfc3339(),
            })
            .await
            .unwrap(),
        AgentControlResult::Existing(stopped.clone())
    );

    let path = format!("/api/v1/agents/{}/stop", agent.id);
    for key in ["settled-stop", "settled-stop", "settled-stop-new-key"] {
        let (status, body) = response(
            &fixture.router,
            request(
                Method::POST,
                &path,
                OWNER,
                Some(key),
                Some(json!({"reason": "owner"})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(body.is_empty());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&stopped)
        );
        assert_eq!(
            store.get_sandbox(&agent.sandbox_id).await.unwrap().as_ref(),
            Some(&sandbox)
        );
        assert_eq!(
            store
                .get_workspace(&agent.workspace_id)
                .await
                .unwrap()
                .as_ref(),
            Some(&workspace)
        );
        assert_eq!(
            store
                .get_worktree(&agent.worktree_id)
                .await
                .unwrap()
                .as_ref(),
            Some(&worktree)
        );
        assert_eq!(store.agent_log(&agent.id, 0, 10).await.unwrap(), history);
        assert_eq!(
            store
                .sandbox_events(&agent.sandbox_id, 0, 10)
                .await
                .unwrap(),
            events
        );
        assert!(store
            .due_agent_work("2099-01-01T00:00:00Z", 10)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .is_empty());
        assert_eq!(registry.runtime_calls.load(Ordering::SeqCst), 0);
    }
    assert_eq!(
        *registry.local_fences.lock().unwrap(),
        vec![(agent.id.clone(), stopped.work.next_fence); 2],
    );
}
