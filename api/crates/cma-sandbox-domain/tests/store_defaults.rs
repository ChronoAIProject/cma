//! A store that does not implement an optional operation refuses it, or reports nothing.
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use cma_runtime_wire::desktop_ownership::DesktopOwnership;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox_event::{SandboxEvent, SandboxEventKind};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::agent_control::{
    AgentControlResult, AgentControlStore, AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
};
use cma_sandbox_domain::store::agent_restart::AgentRestartRequest;
use cma_sandbox_domain::store::{
    AgentControlStoreError, AgentProvenanceBackfillStore, DesktopSessionRequest, Page, PageRequest,
    ProvenanceBackfillOutcome, SandboxEventStore, SandboxSessionStore, SandboxStoreError,
    MAX_PAGE_SIZE,
};
use cma_types::{
    AgentId, Authorization, Caller, OperationClaim, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

const NOW: &str = "2026-01-02T03:04:05Z";

/// Implements only what each port requires.
struct Plain;

#[async_trait]
impl SandboxSessionStore for Plain {
    async fn open_sandbox_session(
        &self,
        _: &SandboxId,
        _: &str,
        _: &str,
    ) -> Result<(), SandboxStoreError> {
        unreachable!()
    }
    async fn renew_sandbox_session(
        &self,
        _: &SandboxId,
        _: &str,
        _: &str,
    ) -> Result<(), SandboxStoreError> {
        unreachable!()
    }
    async fn close_sandbox_session(&self, _: &SandboxId, _: &str) -> Result<(), SandboxStoreError> {
        unreachable!()
    }
    async fn has_open_sandbox_session(
        &self,
        _: &SandboxId,
        _: &str,
    ) -> Result<bool, SandboxStoreError> {
        unreachable!()
    }
}

#[async_trait]
impl AgentControlStore for Plain {
    async fn schedule_agent_stop(
        &self,
        _: AgentStopRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        unreachable!()
    }
    async fn schedule_agent_delete(
        &self,
        _: AgentDeleteRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        unreachable!()
    }
}

#[async_trait]
impl AgentProvenanceBackfillStore for Plain {
    async fn scan_agent_provenance_backfill(
        &self,
        _: &PageRequest,
    ) -> Result<Page<AgentId>, SandboxStoreError> {
        unreachable!()
    }
    async fn backfill_agent_provenance(
        &self,
        _: &AgentId,
    ) -> Result<ProvenanceBackfillOutcome, SandboxStoreError> {
        unreachable!()
    }
}

#[async_trait]
impl SandboxEventStore for Plain {
    async fn append_sandbox_event(
        &self,
        _: &SandboxId,
        _: String,
        _: SandboxEventKind,
    ) -> Result<SandboxEvent, SandboxStoreError> {
        unreachable!()
    }
    async fn sandbox_events(
        &self,
        _: &SandboxId,
        _: u64,
        _: u16,
    ) -> Result<Vec<SandboxEvent>, SandboxStoreError> {
        unreachable!()
    }
}

#[tokio::test]
async fn a_store_without_shared_sessions_refuses_every_claim() {
    let request = DesktopSessionRequest {
        sandbox_id: SandboxId("sandbox".into()),
        session_id: "session".into(),
        runtime: RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        },
    };
    let owned = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "session".into(),
        runtime_id: "runtime".into(),
        boot_id: None,
        epoch: 1,
        issued_at_ms: 1,
        expires_at_ms: 2,
    };
    let refused = Some(SandboxStoreError::Unavailable(
        "shared desktop sessions unavailable".into(),
    ));
    let acquired = Plain.acquire_exclusive_sandbox_session(&request).await;
    assert_eq!(acquired.err(), refused);
    let renewed = Plain
        .renew_exclusive_sandbox_session(&request, &owned)
        .await;
    assert_eq!(renewed.err(), refused);
    let released = Plain.release_exclusive_sandbox_session(&owned).await;
    assert_eq!(released.err(), refused);
}

#[tokio::test]
async fn a_store_without_recovery_or_restart_refuses_both() {
    let owner = SubjectId("owner".into());
    let caller = Caller::new(owner.clone(), Authorization::none());
    let successor = WorktreeId("successor".into());
    let recovered = Plain
        .begin_agent_worktree_recovery(
            &AgentId("agent".into()),
            &caller,
            "operation",
            &successor,
            NOW.into(),
        )
        .await;
    assert_eq!(
        recovered.err(),
        Some(AgentControlStoreError::WorktreeRecoveryConflict)
    );
    let restarted = Plain
        .schedule_agent_restart(AgentRestartRequest {
            target: AgentControlTarget {
                agent_id: AgentId("agent".into()),
                worktree_id: WorktreeId("worktree".into()),
                workspace_id: WorkspaceId("workspace".into()),
                sandbox_id: SandboxId("sandbox".into()),
                owner: owner.clone(),
                expected_status: AgentStatus::Stopped,
                expected_revision: 1,
            },
            caller,
            claim: OperationClaim::new(
                owner,
                "restart",
                "key",
                [0; 32],
                SystemTime::UNIX_EPOCH,
                Duration::ZERO,
            ),
            observed_process: None,
            requested_at: NOW.into(),
        })
        .await;
    assert_eq!(restarted.err(), Some(AgentControlStoreError::Conflict));
}

#[tokio::test]
async fn a_store_without_receipts_reports_none_and_keeps_every_id() {
    let step = Plain.durable_provenance_backfill_step("worker").await;
    assert_eq!(step, Ok(None));
    let ids = vec![AgentId("b".into()), AgentId("a".into())];
    let kept = Plain.filter_missing_provenance(ids.clone()).await;
    assert_eq!(kept, Ok(ids));
    let retry = Plain
        .lifecycle_retry_started_at(&SandboxId("sandbox".into()), NOW)
        .await;
    assert_eq!(retry, Ok(None));
}

#[test]
fn a_page_keeps_its_cursor_and_admits_only_a_bounded_size() {
    for limit in [1, MAX_PAGE_SIZE] {
        let page = PageRequest::new(limit, Some("cursor".into())).unwrap();
        assert_eq!(
            (page.limit, page.cursor.as_deref()),
            (limit, Some("cursor"))
        );
    }
    for limit in [0, MAX_PAGE_SIZE + 1, u16::MAX] {
        assert_eq!(
            PageRequest::new(limit, None),
            Err(SandboxStoreError::InvalidPage)
        );
    }
    let first = PageRequest::default();
    assert_eq!((first.limit, first.cursor), (MAX_PAGE_SIZE, None));
}
