//! A database that does not answer is never taken as an answer.

use super::retained_decisions::{agent, sandbox};
use super::retained_revive_readback::{revive, unreachable_session, unreachable_store, NoRows};
use cma_core_store::lifecycle_execution::agent_rules::decoded_rows;
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;
use cma_core_store::lifecycle_execution::cleanup::CleanupRestoreRecords;
use cma_core_store::lifecycle_transaction::checkpoint_receipt::{
    CheckpointBeginReads, CheckpointChildRecords,
};
use cma_core_store::lifecycle_transaction::reconciliation::{LifecycleReadback, LifecycleReceipt};
use cma_core_store::lifecycle_transaction::reopen_refusal::{
    RefusalFenceError, ReopenRefusalRecords,
};
use cma_core_store::lifecycle_transaction::segmented::{SegmentedChange, SegmentedPublisher};
use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use cma_core_store::sandbox_storage::retirement_prefetch::{
    RetirementPrefetchNames, RetirementPrefetchRequest,
};
use cma_core_store::sandbox_transactions::lost_revive::LostReviveRecords;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::segment_response::ReadObservation;
use cma_operation_runner::fenced_timeout::Confirmed;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::{
    PageRequest, ReopenRefusalFence, SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope,
    SandboxLifecycleMutation, SandboxMutationGuard, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEvent, Workspace};
use layer2_core::{OperationClaim, SandboxId, SubjectId};
use layer3_adapter::{ReleasedRuntime, RuntimeStatus};
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::{ClientSession, Collection, Cursor, SessionCursor};
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

fn is_driver_error<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Driver(_)))
}

fn is_conflict<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn is_unavailable<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Unavailable(_)))
}

#[tokio::test]
async fn an_agent_write_reports_the_failed_read() {
    let (_, store, mut session) = unreachable_session().await;
    let current = agent();
    assert!(is_driver_error(
        store
            .advance_lifecycle_agent(&current, &current, doc! {}, doc! {}, &mut session)
            .await
    ));
    let mut next = agent();
    let mut logs = Vec::new();
    assert!(is_driver_error(
        store
            .finish_lifecycle_text(&current, &mut next, &mut logs, &mut session)
            .await
    ));
    assert_eq!(next, current);
    assert!(logs.is_empty());
}

struct NoReceiptRows;

impl LifecycleReadback for NoReceiptRows {
    type Segment = Agent;

    fn checkpoint_children(&self) -> CheckpointChildRecords {
        CheckpointChildRecords {
            agent: |_| panic!("no Agent row was read"),
            workspace: |_| panic!("no Workspace row was read"),
        }
    }

    fn read_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn segment_agent<'a>(&self, segment: &'a Agent) -> &'a Agent {
        segment
    }

    fn segment_matches<'a>(
        &'a self,
        _segment: &'a Agent,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        panic!("the Sandbox is compared first")
    }

    fn event_matches<'a>(
        &'a self,
        _event: &'a SandboxEvent,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        panic!("the Sandbox is compared first")
    }
}

#[tokio::test]
async fn an_unread_receipt_leaves_the_commit_unknown() {
    let (_, store, mut session) = unreachable_session().await;
    let receipt = LifecycleReceipt {
        segmented: vec![agent()],
        sandbox: sandbox(),
        agents: vec![agent()],
        logs: Vec::new(),
        events: Vec::new(),
        checkpoint_children: None,
    };
    let Err(SandboxStoreError::Unavailable(reason)) = store
        .lifecycle_commit_reader(NoReceiptRows, receipt.clone(), None, "no reply")
        .map(drop)
    else {
        panic!("a commit without an operation time has no snapshot")
    };
    assert!(reason.ends_with("without an operation time: no reply"));

    let time = Some(Timestamp {
        time: 1,
        increment: 1,
    });
    assert!(is_unavailable(
        store
            .lifecycle_commit_reader(NoReceiptRows, receipt.clone(), time, "no reply")
            .unwrap()
            .await
    ));
    assert!(is_unavailable(
        store
            .lifecycle_receipt_matches(&NoReceiptRows, &receipt, &mut session)
            .await
    ));
    // A lifecycle write without a checkpoint recorded no children to compare.
    assert_eq!(
        store
            .checkpoint_children_match(NoReceiptRows.checkpoint_children(), &None, &mut session)
            .await,
        Ok(true)
    );
}

#[derive(Default)]
struct Rows(VecDeque<mongodb::error::Result<Option<Document>>>);

impl CheckpointBeginReads for Rows {
    async fn read_row(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        assert_eq!((collection.name(), id), ("agents", agent().id.as_str()));
        self.0.pop_front().expect("one read for each known Agent")
    }

    async fn read_workspaces(&mut self, _: &SandboxId) -> Result<Vec<Workspace>, ApplyError> {
        panic!("a segmented publication reads no Workspace")
    }
}

impl SegmentedPublisher for Rows {
    type Recorded = ();

    fn replacement_fields(&self, _next: &Agent) -> Result<Document, SandboxStoreError> {
        panic!("a complete log is not published here")
    }

    fn publish<'a>(
        &'a mut self,
        _change: SegmentedChange<'a>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        panic!("a complete log is not published here")
    }
}

pub(super) fn mutation(agents: Vec<Agent>) -> SandboxLifecycleMutation {
    let sandbox = sandbox();
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            expected_revision: sandbox.revision,
            status: sandbox.status,
            op_lease: None,
            runtime: None,
            background_checkpoint: None,
            checkpoint_epoch_high_water: 0,
        },
        sandbox,
        agents: agents
            .into_iter()
            .map(|agent| SandboxLifecycleAgentMutation {
                expected_revision: agent.revision,
                agent,
                logs: Vec::new(),
            })
            .collect(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: "2026-09-05T00:30:02Z".into(),
        events: Vec::new(),
    }
}

#[tokio::test]
async fn only_a_known_stored_agent_can_be_published() {
    let store = unreachable_store().await;
    let known = [agent()];
    let changed = mutation(vec![agent()]);
    let complete = doc! { "document_schema_version": 1_i64 };
    let mut rows = Rows([Ok(Some(complete))].into());
    assert!(store
        .publish_segmented_changes(&mut rows, &known, &changed)
        .await
        .unwrap()
        .is_empty());

    let mut absent = Rows([Ok(None)].into());
    let missing = store
        .publish_segmented_changes(&mut absent, &known, &changed)
        .await;
    assert!(matches!(
        missing,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
    // An Agent outside the captured set is refused without a read.
    let unknown = store
        .publish_segmented_changes(&mut Rows::default(), &[], &changed)
        .await;
    assert!(matches!(
        unknown,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
    let mut silent = Rows([Err(mongodb::error::Error::custom("no reply"))].into());
    assert!(is_driver_error(
        store
            .publish_segmented_changes(&mut silent, &known, &changed)
            .await
    ));
}

#[tokio::test]
async fn an_unread_sandbox_records_no_dispatch() {
    let (_, store, mut session) = unreachable_session().await;
    let expected = sandbox();
    let ctx = revive();
    let observed: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": expected.id.as_str(),
        "generation": ctx.runtime_generation,
        "home_identity": "home",
        "boot_id": "f".repeat(32),
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let dispatch = ReviveBatchDispatch {
        runtime_id: "runtime".into(),
        boot_id: "f".repeat(32),
        home_identity: "home".into(),
        payload_sha256: "a".repeat(64),
        tombstones: Vec::new(),
    };
    let other = RuntimeStatus {
        generation: observed.generation + 1,
        ..observed.clone()
    };
    assert_eq!(
        store
            .confirm_revive_batch_dispatch(&NoRows, &ctx, &expected, &other, &dispatch)
            .await,
        Ok(Confirmed::Superseded)
    );
    assert!(is_unavailable(
        store
            .confirm_revive_batch_dispatch(&NoRows, &ctx, &expected, &observed, &dispatch)
            .await
    ));
    assert!(is_driver_error(
        store
            .stage_revive_batch(&NoRows, &mut session, &expected, &ctx, &dispatch)
            .await
    ));
}

impl LostReviveRecords for NoRows {
    fn revive_child_lease(
        &self,
        _agent: &Agent,
        _revive: &ActiveOpLease,
        _abandoned: Option<&ActiveOpLease>,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        panic!("no parked Agent was read")
    }
}

#[tokio::test]
async fn an_unread_parent_does_not_continue_a_lost_revive() {
    let (_, store, mut session) = unreachable_session().await;
    let lease = revive().lease;
    let mut parked = sandbox();
    parked.hydrate_operation_lease(None);
    assert!(is_conflict(
        store
            .readmit_lost_revive_agents(&NoRows, &mut session, &parked, &lease)
            .await
    ));
    parked.hydrate_operation_lease(Some(lease.clone()));
    assert!(is_driver_error(
        store
            .readmit_lost_revive_agents(&NoRows, &mut session, &parked, &lease)
            .await
    ));

    // Only the current dispatch of a lost runtime asks the server for its deadline.
    let mut lost = sandbox();
    lost.status = SandboxStatus::Reviving;
    let automatic = ActiveOpLease::successor(
        None,
        lost.runtime_loss_operation_id(lost.revision),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        0,
    )
    .unwrap();
    lost.hydrate_operation_lease(Some(automatic.clone()));
    assert_eq!(
        store.dispatched_revive_rollback_due(&lost, &lease).await,
        Ok(false)
    );
    assert!(is_unavailable(
        store
            .dispatched_revive_rollback_due(&lost, &automatic)
            .await
    ));
}

#[tokio::test]
async fn an_unread_parent_is_not_retired() {
    let (_, store, mut session) = unreachable_session().await;
    let expected = sandbox();
    let names = RetirementPrefetchNames {
        issuance: "issuance",
        credentials: "credentials",
        credential_projection: doc! { "_id": 1 },
        revocations: "revocations",
        account_deletions: "account_deletions",
        model_budgets: "model_budgets",
        bindings: "bindings",
        usage: "usage",
    };
    let request = RetirementPrefetchRequest {
        sandbox_id: &expected.id,
        owner: &expected.owner,
        claim: None,
        segmented: true,
        active_proofs: true,
    };
    let read = store
        .load_retirement_prefetch(
            &names,
            request,
            |_| -> Result<(), ApplyError> { panic!("no parent was read") },
            &mut session,
        )
        .await;
    assert!(is_driver_error(read));
}

/// A store without release lanes or a second member.
struct Refusals {
    records_owners: bool,
    separate_member: bool,
}

impl ReopenRefusalRecords for Refusals {
    fn records_owners(&self) -> bool {
        self.records_owners
    }

    fn admits_member(&self, _instance: &str) -> bool {
        self.separate_member
    }

    fn fence_owner<'a>(
        &'a self,
        _owner: &'a OwnershipToken,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::SequenceConflict)) })
    }

    fn records_lanes(&self) -> bool {
        false
    }

    fn fence_lane<'a>(
        &'a self,
        _released: &'a ReleasedRuntime,
        _lane: ReleasedLane,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        panic!("no lane is recorded")
    }

    fn read_agent(&self, _row: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("no Agent row was read")
    }
}

#[tokio::test]
async fn a_refusal_is_fenced_before_its_agent_is_read() {
    let (_, store, mut session) = unreachable_session().await;
    let mut refusal = ReopenRefusalFence {
        agent_id: agent().id,
        agent_revision: agent().revision,
        checkpoint: None,
        owner: None,
        released: None,
    };
    let mut fence = async |records_owners, separate_member, refusal: &ReopenRefusalFence| {
        let records = Refusals {
            records_owners,
            separate_member,
        };
        store
            .fence_reopen_refusal(&records, &sandbox(), refusal, &mut session)
            .await
    };
    // Without recorded owners only the Agent row is left to compare.
    assert!(matches!(
        fence(false, false, &refusal).await,
        Err(RefusalFenceError::Apply(ApplyError::Driver(_)))
    ));
    // A store that records owners needs one.
    assert!(matches!(
        fence(true, false, &refusal).await,
        Err(RefusalFenceError::Apply(ApplyError::Domain(
            SandboxStoreError::Conflict
        )))
    ));
    refusal.owner = Some(OwnershipToken {
        agent_id: agent().id,
        instance_id: "member-b".into(),
        epoch: 1,
        protocol: 1,
    });
    assert!(matches!(
        fence(true, false, &refusal).await,
        Err(RefusalFenceError::Apply(ApplyError::Domain(
            SandboxStoreError::SequenceConflict
        )))
    ));
    let Err(RefusalFenceError::NeedMember(member)) = fence(true, true, &refusal).await else {
        panic!("another member is admitted before its owner is fenced")
    };
    assert_eq!(member, "member-b");
}

struct NoRestore;

impl CleanupRestoreRecords for NoRestore {
    fn publication_scoped(&self) -> bool {
        panic!("no transaction was started")
    }

    fn fence<'a>(
        &'a self,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        panic!("no transaction was started")
    }

    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn versioned(&self, _filter: Document) -> Document {
        panic!("no Sandbox row was read")
    }
}

#[tokio::test]
async fn an_unstarted_cleanup_restores_nothing() {
    let store = unreachable_store().await;
    assert!(is_unavailable(
        store
            .retired_runtime_cleanup_plan(&NoRestore, &sandbox())
            .await
    ));
}

#[tokio::test]
async fn reuse_is_read_only_when_an_active_sandbox_stops() {
    let (_, store, mut session) = unreachable_session().await;
    let mut active = sandbox();
    active.status = SandboxStatus::Active;
    let mut pausing = sandbox();
    pausing.status = SandboxStatus::Pausing;
    assert!(!store
        .legacy_reuse_blocks_quiescence(&pausing, &pausing, &mut session)
        .await
        .unwrap());
    assert!(store
        .legacy_reuse_blocks_quiescence(&active, &pausing, &mut session)
        .await
        .is_err());
    assert!(store
        .pending_legacy_reuse(&active.id, &mut session)
        .await
        .is_err());
}

#[tokio::test]
async fn an_unread_receipt_is_not_reported_as_absent() {
    let store = unreachable_store().await;
    assert!(is_unavailable(
        store
            .retirement_receipt_reader(doc! { "_id": "sandbox" })
            .await
    ));
    let claim = OperationClaim::new(
        SubjectId("owner".into()),
        "retire",
        "key",
        [1; 32],
        SystemTime::UNIX_EPOCH,
        Duration::from_secs(1),
    );
    assert!(is_unavailable(store.committed_claim_reader(&claim).await));
}

struct UnansweredRead;

impl ReadObservation for UnansweredRead {
    async fn next(
        &mut self,
        _cursor: &mut SessionCursor<Document>,
        _session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        panic!("the query was not answered")
    }

    fn complete(&mut self) {
        panic!("an unanswered read is not complete")
    }
}

fn unanswered_row<'a>(
    _read: &'a mut UnansweredRead,
    _cursor: &'a mut Cursor<Document>,
) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>> {
    panic!("the query was not answered")
}

#[tokio::test]
async fn an_unread_agent_list_is_not_an_empty_one() {
    let (_, store, mut session) = unreachable_session().await;
    // Counts the reads that began. A read without an answer never completes.
    let reads = AtomicUsize::new(0);
    let observe = |collection: &str| {
        assert_eq!(collection, "agents");
        reads.fetch_add(1, Ordering::Relaxed);
        UnansweredRead
    };
    let decode_agent =
        |_: &Document| -> Result<Agent, SandboxStoreError> { panic!("no Agent row was read") };
    let id = SandboxId("sandbox".into());
    // An invalid page size is refused before the read is counted.
    for limit in [0, MAX_PAGE_SIZE + 1] {
        let page = PageRequest {
            cursor: None,
            limit,
        };
        assert!(matches!(
            store
                .sandbox_agent_page(&id, &page, observe, unanswered_row, decode_agent)
                .await,
            Err(SandboxStoreError::InvalidPage)
        ));
    }
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    let page = PageRequest {
        cursor: Some("agent".into()),
        limit: MAX_PAGE_SIZE,
    };
    assert!(is_unavailable(
        store
            .sandbox_agent_page(&id, &page, observe, unanswered_row, decode_agent)
            .await
    ));
    assert!(matches!(
        store
            .load_sandbox_agents(&id, &mut session, observe, decode_agent)
            .await,
        Err(LifecycleLoadError::Driver(_))
    ));
    assert_eq!(reads.load(Ordering::Relaxed), 2);
}

#[test]
fn a_list_holds_every_row_or_none() {
    let read = Cell::new(0);
    let decode = |row: &i32| {
        read.set(read.get() + 1);
        if *row < 0 {
            Err(*row)
        } else {
            Ok(row * 10)
        }
    };
    assert_eq!(decoded_rows(&[], decode), Ok(vec![]));
    assert_eq!(decoded_rows(&[1, 2, 3], decode), Ok(vec![10, 20, 30]));
    assert_eq!(read.replace(0), 3);
    // The first row that cannot be read ends the list.
    assert_eq!(decoded_rows(&[1, -2, -3, 4], decode), Err(-2));
    assert_eq!(read.get(), 2);
}
