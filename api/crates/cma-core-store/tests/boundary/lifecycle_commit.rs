use super::image_update_followup::driver_error;
use super::image_update_permits::sandbox as rotating;
use super::played_server::{self, aborted, refused};
use super::retained_decisions::{agent, sandbox};
use super::retained_revive_readback::unreachable_session;
use super::sandbox_operation_completion::update;
use super::unanswered_reads::mutation;
use cma_core_store::agent_log_segments::transaction_scope::TransactionScope;
use cma_core_store::agent_log_segments::writer_plan::AppendCapacity;
use cma_core_store::lifecycle_execution::cleanup::CleanupRestoreRecords;
use cma_core_store::lifecycle_transaction::checkpoint_receipt::CheckpointChildRecords;
use cma_core_store::lifecycle_transaction::commit::rules::*;
use cma_core_store::lifecycle_transaction::commit::staging::{
    lifecycle_event, lifecycle_filter, segmented_agent_filter,
};
use cma_core_store::lifecycle_transaction::commit::{
    LifecycleCalls, LifecycleChange, LifecycleError,
};
use cma_core_store::lifecycle_transaction::integrity_write::materialize_logs;
use cma_core_store::lifecycle_transaction::reconciliation::{LifecycleReadback, LifecycleReceipt};
use cma_core_store::sandbox_transactions::image_update_recovery::recovery_quiescence_filter;
use cma_core_store::sandbox_transactions::retained_agents::LogAppend;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::work_claim_authority::sandbox_claim;
use cma_core_store::{work_publication, CoreStore};
use cma_operation_runner::agent_ownership::member_admission::{admit_write, MemberAdmission};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, RetainedRuntimeTransition,
    RetainedRuntimeTransitionRequest, Sandbox, SandboxEvent, SandboxEventKind,
    SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
    SandboxUnpublishedRecoveryQuiescence, SandboxWorkLease,
};
use layer2_core::AgentId;
use layer3_adapter::RetainedStartupPolicyPredecessor;
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::ClientSession;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const AT: &str = "2026-09-05T00:30:02Z";

fn unwritten<T>(what: &str) -> T {
    panic!("{what}")
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

/// A store that decodes no row. It counts the sessions that asked for its permits.
#[derive(Clone, Default)]
struct Rows {
    gate: Option<Arc<MemberAdmission>>,
    opened: Arc<AtomicUsize>,
}

impl Rows {
    fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }
}

impl LifecycleReadback for Rows {
    type Segment = Vec<AgentLogEntry>;

    fn checkpoint_children(&self) -> CheckpointChildRecords {
        CheckpointChildRecords {
            agent: |_| unwritten("no Agent row was read"),
            workspace: |_| unwritten("no Workspace row was read"),
        }
    }

    fn read_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        unwritten("no Sandbox row was read")
    }

    fn segment_agent<'a>(&self, _segment: &'a Self::Segment) -> &'a Agent {
        unwritten("the Sandbox is compared first")
    }

    fn segment_matches<'a>(
        &'a self,
        _segment: &'a Self::Segment,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        unwritten("the Sandbox is compared first")
    }

    fn event_matches<'a>(
        &'a self,
        _event: &'a SandboxEvent,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        unwritten("the Sandbox is compared first")
    }
}

impl CleanupRestoreRecords for Rows {
    fn publication_scoped(&self) -> bool {
        unwritten("a lifecycle commit asks for no publication scope")
    }

    fn fence<'a>(
        &'a self,
        _session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        unwritten("no transaction was started")
    }

    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        unwritten("no Sandbox row was read")
    }

    fn versioned(&self, filter: Document) -> Document {
        filter
    }
}

/// Without a server no step of another owner is reached after the session.
fn calls() -> LifecycleCalls<Rows, u64> {
    LifecycleCalls {
        reopened_members: |_, _| vec!["member-c".into()],
        admission: |store| {
            store.opened.fetch_add(1, Ordering::SeqCst);
            store.gate.as_deref()
        },
        read_agents: |_, _, _| unwritten("no Agent was read"),
        read_workspaces: |_, _, _| unwritten("no Workspace was read"),
        fence_checkpoint_in_scope: |_, _, _, _| unwritten("no checkpoint was fenced"),
        fence_checkpoint: |_, _, _, _| unwritten("no checkpoint was fenced"),
        sandbox_fields: |next| Ok(doc! {"name": &next.name}),
        agent_fields: |_| unwritten("no Agent was written"),
        publish_segments: |_, _, _| unwritten("no segment was written"),
        segment_logs: |segment| segment,
        read_log: |_, _, agent| {
            assert_eq!(agent.id, self::agent().id);
            Box::pin(async { Ok(9) })
        },
        entry_count: |entries| *entries,
        append: |(current, next), logs, capacity, entries| {
            assert_eq!((current.id == next.id, logs.len(), entries), (true, 1, 9));
            assert!(matches!(capacity, AppendCapacity::StopOrFailure));
            Ok(LogAppend {
                integrity: doc! {"entries": 10_i64},
                documents: Vec::new(),
            })
        },
        fence_reopened_owners: |_, _, _| unwritten("no owner was fenced"),
        record_saved: |_, _, _, _| unwritten("no revision was metered"),
        append_event: |_, _, _, _, _| unwritten("no event was written"),
        wait: |reader| Box::pin(async move { Ok(reader.await) }),
    }
}

fn change(mutation: &SandboxLifecycleMutation) -> LifecycleChange<'_> {
    LifecycleChange {
        mutation,
        recovery: None,
    }
}

async fn unreachable() -> CoreStore {
    unreachable_session().await.1
}

#[test]
fn contention_and_new_owners_are_counted_apart() {
    let mut spent = Attempts::default();
    let mut waits = Vec::new();
    while let AttemptNext::Run {
        spent: next,
        delay_ms,
    } = next_attempt(spent, 7, AttemptCause::Contention)
    {
        waits.push(delay_ms.unwrap());
        spent = next;
    }
    assert_eq!(waits, [10, 20, 40, 80, 80, 80]);
    // New owners wait for nothing and have a limit of their own.
    let mut refreshes = 0;
    while let AttemptNext::Run {
        spent: next,
        delay_ms: None,
    } = next_attempt(spent, 7, AttemptCause::Members)
    {
        refreshes += 1;
        assert_eq!(next.contended, 6);
        spent = next;
    }
    assert_eq!(refreshes, 7);
    assert_eq!(
        next_attempt(Attempts::default(), 0, AttemptCause::Contention),
        AttemptNext::Stop
    );
}

#[test]
fn a_segmented_log_fences_its_checkpoint_first() {
    assert!(!checkpoint_fence_follows_scope(Some(doc! {})));
    assert!(checkpoint_fence_follows_scope(None::<Document>));
    assert_eq!(
        segmented_agent_filter(&sandbox().id),
        doc! {
            "sandbox_id": "sbx_lifecycle",
            "$or": [
                {"document_schema_version": {"$ne": 1_i64}},
                {"agent_log_format": {"$exists": true}},
            ],
        }
    );
}

#[test]
fn a_published_agent_is_not_written_again() {
    assert!(!change_is_written_here(Some(&[0_u8][..])));
    assert!(change_is_written_here(None::<&[u8]>));
}

#[test]
fn a_text_ends_with_its_turn() {
    for (stored, next, changes) in [
        (None, None, false),
        (Some(3), Some(3), false),
        (Some(3), Some(4), true),
        (Some(3), None, true),
        (None, Some(3), true),
    ] {
        assert_eq!(active_turn_changes(stored, next), changes);
    }
}

/// The event that ends the source of an update.
fn quiesced() -> SandboxEventKind {
    SandboxEventKind::RuntimeRecoveryQuiesced {
        receipt: Box::new(SandboxUnpublishedRecoveryQuiescence {
            operation_id: "update".into(),
            runtime_id: "runtime".into(),
            runtime_generation: 6,
            home_identity: "home".into(),
            boot_id: None,
            provider_plan_sha256: "a".repeat(64),
            runtime_process_absent: true,
            conversations: Vec::new(),
            completed_at: AT.into(),
        }),
    }
}

/// A reviving Sandbox whose admitted transition belongs to this operation.
fn transition() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Reviving;
    let kind = MajorOpKind::ReviveSandbox;
    let lease = ActiveOpLease::successor(None, "revive".into(), kind, "member-a".into(), 0);
    sandbox.hydrate_operation_lease(lease);
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: AT.into(),
        observed_version: "image".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "image".into(),
            requested_at: AT.into(),
            automatic: false,
            started_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: Some(Box::new(RetainedRuntimeTransition {
                request: RetainedRuntimeTransitionRequest {
                    sandbox_id: sandbox.id.clone(),
                    owner: sandbox.owner.clone(),
                    expected_revision: 1,
                    grant_id: "grant".into(),
                    policy_revision: 1,
                    predecessor: RetainedStartupPolicyPredecessor {
                        uid: "uid".into(),
                        resource_version: "11".into(),
                        request_sha256: "a".repeat(64),
                        home_identity: "home".into(),
                        image: "image".into(),
                        generation: 6,
                        journal_recovery: false,
                    },
                    target_image: "image".into(),
                    target_config_digest: "digest".into(),
                    journal_recovery: false,
                },
                successor_generation: 7,
                operation_id: "revive".into(),
            })),
        }),
    });
    sandbox
}

#[test]
fn a_source_ends_only_with_its_event() {
    use LifecycleGuard::{Claim, Recovery, Refuse, Revision};
    let guard = |events: &[LifecycleEvent], operation, transition| {
        lifecycle_guard(events, |event| *event, operation, transition)
    };
    let (ends, other) = ([LifecycleEvent::RecoveryQuiesced], [LifecycleEvent::Other]);
    for transition in [false, true] {
        assert_eq!(guard(&ends, true, transition), Recovery);
        assert_eq!(guard(&ends, false, transition), Refuse);
        assert_eq!(guard(&other, true, transition), Refuse);
    }
    assert_eq!(guard(&other, false, true), Claim);
    assert_eq!(guard(&other, false, false), Revision);

    let mut ctx = update(OpExecPhase::Executing);
    let current = rotating(&ctx);
    ctx.sandbox_id = current.id.clone();
    let revision = |sandbox: &Sandbox| {
        doc! {
            "_id": sandbox.id.as_str(),
            "document_schema_version": 1_i64,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "revision": sandbox.revision as i64,
        }
    };
    let published = |filter: Document, sandbox: &Sandbox| {
        work_publication::sandbox(filter, sandbox.id.as_str()).unwrap()
    };
    let silent = mutation(Vec::new());
    let mut ending = mutation(Vec::new());
    ending.events = vec![SandboxEventKind::Created, quiesced()];
    let recovering = |mutation| LifecycleChange {
        mutation,
        recovery: Some(&ctx),
    };
    // The event and its operation belong together.
    assert!(conflicts(lifecycle_filter(&current, change(&ending))));
    assert!(conflicts(lifecycle_filter(&current, recovering(&silent))));
    let own = recovery_quiescence_filter(&ctx, &current, revision(&current)).unwrap();
    assert_eq!(
        lifecycle_filter(&current, recovering(&ending)).unwrap(),
        published(own, &current)
    );
    assert_eq!(
        lifecycle_filter(&sandbox(), change(&silent)).unwrap(),
        published(revision(&sandbox()), &sandbox())
    );
    // An admitted transition is changed only by the worker that holds its claim.
    let mut current = transition();
    current.work.lease = None;
    assert!(conflicts(lifecycle_filter(&current, change(&silent))));
    current.work.lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 4,
        expires_at: AT.into(),
    });
    let claimed = doc! {"$and": [revision(&current), sandbox_claim(&current).unwrap()]};
    assert_eq!(
        lifecycle_filter(&current, change(&silent)).unwrap(),
        published(claimed, &current)
    );
}

#[test]
fn the_ending_event_counts_wherever_it_stands() {
    let mut ctx = update(OpExecPhase::Executing);
    let current = rotating(&ctx);
    ctx.sandbox_id = current.id.clone();
    let revision = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": 1_i64,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "revision": current.revision as i64,
    };
    let published =
        |filter: Document| work_publication::sandbox(filter, current.id.as_str()).unwrap();
    let own = recovery_quiescence_filter(&ctx, &current, revision.clone()).unwrap();
    let (own, plain) = (published(own), published(revision));

    // The events of the change, and whether one of them ends the source.
    for (events, ends) in [
        (Vec::new(), false),
        (vec![SandboxEventKind::Created], false),
        (
            vec![SandboxEventKind::Revived, SandboxEventKind::Created],
            false,
        ),
        (vec![quiesced()], true),
        (vec![quiesced(), SandboxEventKind::Created], true),
        (vec![SandboxEventKind::Created, quiesced()], true),
    ] {
        assert_eq!(source_ended(&events, lifecycle_event), ends, "{events:?}");
        for event in &events {
            assert_eq!(
                lifecycle_event(event) == LifecycleEvent::RecoveryQuiesced,
                *event == quiesced(),
                "{event:?}"
            );
        }
        let mut changed = mutation(Vec::new());
        changed.events = events;
        let alone = lifecycle_filter(&current, change(&changed));
        let recovering = lifecycle_filter(
            &current,
            LifecycleChange {
                mutation: &changed,
                recovery: Some(&ctx),
            },
        );
        if ends {
            assert!(conflicts(alone));
            assert_eq!(recovering.unwrap(), own);
        } else {
            assert_eq!(alone.unwrap(), plain);
            assert!(conflicts(recovering));
        }
    }
}

/// A busy permit ends the change at its deadline. The paused clock needs no server.
#[tokio::test(start_paused = true)]
async fn an_unopened_session_stages_nothing() {
    let store = unreachable().await;
    let mutation = mutation(vec![agent()]);
    let gate = Arc::new(MemberAdmission::new("local".into()));
    let later = tokio::time::Instant::now() + Duration::from_secs(60);
    let held = admit_write(Some(&gate), "member-c", later, "another write").await;
    assert!(held.as_ref().unwrap().is_some());
    let rows = Rows {
        gate: Some(Arc::clone(&gate)),
        ..Rows::default()
    };
    let result = store
        .commit_lifecycle(&rows, change(&mutation), &calls())
        .await;
    let late = SandboxStoreError::Unavailable("member write admission deadline exceeded".into());
    assert_eq!(result, Err(late));
    assert_eq!(rows.opened(), 1);
    drop(held);
}

#[tokio::test]
async fn only_an_aborted_start_is_tried_again() {
    let (client, server) = played_server::start().await;
    let store = CoreStore::new(client.database(played_server::DATABASE));
    let mutation = mutation(vec![agent()]);
    // A lost driver ends the change at once.
    server.lock().unwrap().starts.push_back(refused());
    let rows = Rows::default();
    let result = store
        .commit_lifecycle(&rows, change(&mutation), &calls())
        .await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(rows.opened(), 1);

    // Contention waits 10, 20, 40 and 80 ms and is then a conflict.
    let replies = std::iter::repeat_with(aborted).take(5);
    server.lock().unwrap().starts.extend(replies);
    let rows = Rows::default();
    let started = Instant::now();
    let result = store
        .commit_lifecycle(&rows, change(&mutation), &calls())
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(rows.opened(), 5);
    assert!(started.elapsed() >= Duration::from_millis(150));
}

#[tokio::test]
async fn an_unanswered_start_stages_nothing() {
    let store = unreachable().await;
    let rows = Rows::default();
    let mutation = mutation(vec![agent()]);
    // The snapshot barrier fails, so not even the work fence is asked.
    assert!(matches!(
        store
            .commit_lifecycle(&rows, change(&mutation), &calls())
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(rows.opened(), 1);
    let (_, _, mut session) = unreachable_session().await;
    assert!(TransactionScope::start(&mut session).await.is_err());
}

#[tokio::test]
async fn an_untimed_commit_stays_unknown() {
    let store = unreachable().await;
    let receipt = || LifecycleReceipt::<Vec<AgentLogEntry>> {
        segmented: Vec::new(),
        sandbox: sandbox(),
        agents: Vec::new(),
        logs: Vec::new(),
        events: Vec::new(),
        checkpoint_children: None,
    };
    let lost = || driver_error(&["UnknownTransactionCommitResult"]);
    let rows = Rows::default();
    let confirm = async |time, calls: &LifecycleCalls<Rows, u64>| {
        let read = store.confirm_lifecycle(&rows, receipt(), time, lost(), calls);
        match read.await {
            Err(SandboxStoreError::Unavailable(text)) => text,
            other => panic!("the commit is confirmed as {other:?}"),
        }
    };
    let time = Some(Timestamp {
        time: 1,
        increment: 1,
    });
    let error = lost().to_string();
    let untimed = confirm(None, &calls()).await;
    assert!(untimed.ends_with(&format!("without an operation time: {error}")));
    // The reader itself answers when it runs to its end.
    confirm(time, &calls()).await;
    let limited = LifecycleCalls {
        wait: |_| Box::pin(async { Err("the limit was reached".into()) }),
        ..calls()
    };
    assert_eq!(
        confirm(time, &limited).await,
        format!("the limit was reached; ambiguous commit: {error}")
    );
}

#[tokio::test]
async fn only_a_stored_agent_is_prepared() {
    let (_, store, mut session) = unreachable_session().await;
    let rows = Rows::default();
    let known = [agent()];
    let mut foreign = agent();
    foreign.id = AgentId("agt_foreign".into());
    let unknown = mutation(vec![agent(), foreign]);
    let none = BTreeMap::new();
    let kind = AgentLogKind::ConversationOpened {
        conversation_id: "conversation".into(),
        runtime_generation: 6,
    };
    let mut changed = mutation(vec![agent()]);
    changed.agents[0].logs = vec![kind];
    let calls = calls();

    // The log of the stored Agent is counted and its new entry follows the head.
    let whole = store
        .prepare_changes(&rows, &known, (&changed, &none), &mut session, &calls)
        .await
        .map_err(|_| ())
        .unwrap();
    let head = agent().conversation.last_seq;
    let entries = materialize_logs(&agent().id, head, &changed.agents[0].logs, AT).unwrap();
    assert_eq!(whole.rows, [(agent(), 9)]);
    assert_eq!(whole.logs, entries);
    assert_eq!(whole.agents.len(), 1);
    assert_eq!(whole.agents[0].next, agent());
    assert_eq!(whole.agents[0].log.integrity, doc! {"entries": 10_i64});

    // A segmented Agent only gives its published entries.
    let recorded = BTreeMap::from([(agent().id, entries.clone())]);
    let segmented = store
        .prepare_changes(&rows, &known, (&changed, &recorded), &mut session, &calls)
        .await
        .map_err(|_| ())
        .unwrap();
    assert_eq!(segmented.rows, [(agent(), head)]);
    assert_eq!(segmented.logs, entries);
    assert!(segmented.agents.is_empty());

    let missing = store
        .prepare_changes(&rows, &known, (&unknown, &recorded), &mut session, &calls)
        .await;
    assert!(matches!(
        missing,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
    // A changed turn needs the stored text first.
    let mut ended = changed;
    ended.agents[0].agent.conversation.active_turn = Some(41);
    let unread = store
        .prepare_changes(&rows, &known, (&ended, &none), &mut session, &calls)
        .await;
    assert!(matches!(unread, Err(ApplyError::Driver(_))));
}

#[tokio::test]
async fn an_unanswered_write_advances_nothing() {
    let (_, store, mut session) = unreachable_session().await;
    let mutation = mutation(Vec::new());
    // No revision is metered for a write without a reply.
    let written = store
        .advance_lifecycle_sandbox(
            &Rows::default(),
            &sandbox(),
            change(&mutation),
            &mut session,
            &calls(),
        )
        .await;
    assert!(matches!(written, Err(ApplyError::Driver(_))));
    let needs = LifecycleError::from(conflict());
    assert!(matches!(
        needs,
        LifecycleError::Apply(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}
