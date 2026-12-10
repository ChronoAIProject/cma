use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use layer2_core::{
    resource_access::{
        OrganizationOwnershipEvidence, ResourceActor, ResourceOwner, ResourcePolicyRecord,
    },
    sandbox::{
        store::{AgentLogStore, AgentStore, SandboxEventStore, SandboxStore, WorkspaceStore},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, RetainedReopenError, RetainedReopenProof,
        RetainedReopenService, RetainedReopenVerifier, RetainedSuspendedReopenProof, SandboxStatus,
    },
    Authorization, Caller, Capability, SubjectId,
};

use super::super::mongo_fixtures::{legacy_request, row, save_failed_revival};
use super::*;
use crate::store::{
    agent_log::log_document, agents::agent_document,
    sandbox_maintenance::mongo_integration_tests::database, sandboxes::sandbox_replacement_fields,
};

const AT: &str = "2026-09-05T00:30:00Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn public_idle_replay_requires_the_original_numbered_receipt_after_pause() {
    use crate::store::{
        sandbox_events::{append_in_transaction, TransactionEventError},
        sandbox_mongo::start_transaction,
    };
    use layer2_core::sandbox::{
        lifecycle::OpExecPhase, SandboxEventKind, SandboxReviveFailureClass,
    };

    let (client, name, store) = database().await;
    let mut request =
        super::super::mongo_fixtures::reopen_fixture(&store, "sbx_public_idle_replay").await;
    request.proof.observed_boot = "d".repeat(32);
    let id = request.snapshot.retained.sandbox.id.clone();
    let key = request.key_sha256.clone();
    let accepted = store.admit_retained_reopen(request).await.unwrap();
    let mut parent = store.get_sandbox(&id).await.unwrap().unwrap();
    let revive = parent.in_flight_operation().unwrap();
    assert_eq!(revive.op_id, accepted.operation_id);
    let mut pause = ActiveOpLease::successor(
        Some(revive),
        "fixture-pause-successor".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        20_000,
    )
    .unwrap();
    pause.phase = OpExecPhase::FencingRollback;

    // Model retained failure and a later Pause while keeping the admitted idle event.
    let historical_generation = 7;
    let failure = SandboxReviveFailureClass::RestoreFailed.typed_failure("fixture reopen failed");
    let at = parent.updated_at.clone();
    parent.lifecycle.home_recovery = None;
    parent.lifecycle.paused_notice = None;
    parent.lifecycle.next_authority = historical_generation + 1;
    parent.work.settle(at.clone());
    parent
        .transition(SandboxStatus::Failed, at.clone(), Some(failure.clone()))
        .unwrap();
    parent.revision += 1;
    parent.hydrate_operation_lease(Some(pause.clone()));
    parent.validate().unwrap();
    let mut fields = sandbox_replacement_fields(&parent).unwrap();
    fields.insert("op_lease", record_bson(&pause).unwrap());
    let filter = doc! { "_id": id.as_str() };
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let update = store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! { "$set": fields, "$unset": { transaction::ADMITTED_FENCE_FIELD: "" } },
        )
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(update.modified_count, 1);
    match append_in_transaction(
        &store,
        &mut session,
        &id,
        at,
        SandboxEventKind::Failed { failure },
    )
    .await
    {
        Ok(_) => session.commit_transaction().await.unwrap(),
        Err(TransactionEventError::Domain(error)) => panic!("{error}"),
        Err(TransactionEventError::Driver(error)) => panic!("{error}"),
    }
    let previous_format = row(&store, &id).await;
    assert!(!previous_format.contains_key(transaction::ADMITTED_FENCE_FIELD));
    assert!(
        previous_format
            .get_i64(transaction::EVENT_SEQ_FIELD)
            .unwrap()
            > 0
    );
    assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(parent.clone()));
    let replay = store.retained_reopen_replay(&id).await.unwrap().unwrap();
    assert_eq!(replay.owner, parent.owner);
    assert_eq!(replay.expected_revision + 1, accepted.revision);
    assert_eq!(replay.key_sha256, key);
    assert_eq!(replay.accepted, accepted);

    let operation = format!("{FIELD}.accepted.operation_id");
    let replacement = format!("sandbox-lifecycle-v1:{id}:{historical_generation}");
    let update = store
        .sandboxes
        .update_one(filter, doc! { "$set": { operation: &replacement } })
        .await
        .unwrap();
    assert_eq!(update.modified_count, 1);
    assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(parent));
    let substituted = row(&store, &id).await;
    assert_eq!(
        transaction::read_receipt(&substituted)
            .unwrap()
            .unwrap()
            .accepted
            .operation_id,
        replacement
    );
    assert!(matches!(
        store.retained_reopen_replay(&id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[path = "suspended_assessment_tests.rs"]
mod assessment;

#[path = "repeat_tests.rs"]
mod repeat;

#[path = "suspended_worker_stack_tests.rs"]
mod worker_stack;

/// Fixtures and selector scenarios here are pinned on the heap before their
/// caller polls them, so libtest-thread frames hold handles, not their state.
fn live<'a>(
    store: &'a MongoSandboxStore,
    id: &'a str,
    active: bool,
) -> impl std::future::Future<Output = Agent> + 'a {
    Box::pin(build_live(store, id, active))
}

async fn build_live(store: &MongoSandboxStore, id: &str, active: bool) -> Agent {
    let original = super::super::mongo_fixtures::reopen_fixture(store, id).await;
    let agent = original.snapshot.retained.agents[0].clone();
    let generation = original
        .snapshot
        .retained
        .sandbox
        .runtime
        .unwrap()
        .provision_generation
        .unwrap();
    set_live_child(store, agent, generation, active).await
}

fn set_live_child(
    store: &MongoSandboxStore,
    agent: Agent,
    generation: u64,
    active: bool,
) -> impl std::future::Future<Output = Agent> + '_ {
    Box::pin(write_live_child(store, agent, generation, active))
}

async fn write_live_child(
    store: &MongoSandboxStore,
    mut agent: Agent,
    generation: u64,
    active: bool,
) -> Agent {
    agent.status = if active {
        AgentStatus::Working
    } else {
        AgentStatus::Ready
    };
    agent.conversation.runtime_generation = Some(generation);
    agent.conversation.active_turn = active.then_some(3);
    let mut events = vec![
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: generation,
        },
    ];
    if active {
        events.push(AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        });
        events.push(AgentLogKind::OwnerMessage {
            content: "retained input fixture".into(),
        });
    }
    agent.conversation.last_seq = events.len() as u64;
    store
        .agents
        .replace_one(
            doc! {"_id":agent.id.as_str()},
            agent_document(&agent).unwrap(),
        )
        .await
        .unwrap();
    store
        .agent_log
        .delete_many(doc! {"agent_id":agent.id.as_str()})
        .await
        .unwrap();
    store
        .agent_log
        .insert_many(events.into_iter().enumerate().map(|(i, kind)| {
            log_document(&AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: i as u64 + 1,
                appended_at: AT.into(),
                kind,
            })
            .unwrap()
        }))
        .await
        .unwrap();
    agent
}

struct Verifier {
    calls: AtomicUsize,
    arrivals: Option<tokio::sync::Barrier>,
}

#[async_trait::async_trait]
impl RetainedReopenVerifier for Verifier {
    async fn verify(
        &self,
        _: &RetainedReopenSnapshot,
    ) -> Result<RetainedReopenProof, SandboxStoreError> {
        panic!("suspended admission must not attempt idle reopening")
    }

    async fn verify_suspended(
        &self,
        snapshot: &RetainedReopenSnapshot,
    ) -> Result<RetainedSuspendedReopenProof, SandboxStoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(arrivals) = &self.arrivals {
            arrivals.wait().await;
        }
        proof(snapshot)
    }
}

fn proof(
    snapshot: &RetainedReopenSnapshot,
) -> Result<RetainedSuspendedReopenProof, SandboxStoreError> {
    let source = snapshot.suspended_source()?;
    Ok(RetainedSuspendedReopenProof {
        binding: source.binding.clone(),
        home_identity: source.home_identity,
    })
}

/// Builds a selector's scenario in this frame and pins it on the heap. The
/// selector polls it to completion on its own runtime and task.
fn pinned<F: std::future::Future>(build: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(build())
}

/// The owner epochs a suspended reopen reads back on admission and after a
/// cross-member takeover. Without a durable epoch the admitted Revive leaves it
/// pending (stored null, read back as 0) until its replacement binds, and a
/// takeover keeps it pending. A durable epoch is carried into the admission
/// unchanged, kept by the incumbent, and advanced by one on takeover.
fn owner_epochs(durable: Option<u64>) -> (u64, u64) {
    durable.map_or((0, 0), |epoch| (epoch, epoch + 1))
}

/// The stored form of a read-back owner epoch: 0 is the pending null.
fn stored_epoch(epoch: u64) -> Bson {
    if epoch == 0 {
        Bson::Null
    } else {
        Bson::Int64(i64::try_from(epoch).unwrap())
    }
}

/// Record a durable owner epoch on the retained row before admission.
fn seed_durable_epoch<'a>(
    client: &'a mongodb::Client,
    name: &'a str,
    sandbox: &'a layer2_core::sandbox::Sandbox,
    durable: Option<u64>,
) -> impl std::future::Future<Output = ()> + 'a {
    use crate::dependency_test_support::owner_epoch_contract::seed_owner_epoch;

    Box::pin(async move {
        if let Some(epoch) = durable {
            seed_owner_epoch(client, name, sandbox, i64::try_from(epoch).unwrap()).await;
        }
    })
}

fn caller(owner: SubjectId) -> Caller {
    Caller::new(owner, Authorization::new([Capability::UseOwnSandboxes]))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_admission_refuses_changed_membership_and_organization_ownership() {
    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_authority", false).await;
    let id = &child.sandbox_id;
    let snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    let mut request = RetainedSuspendedReopenRequest {
        repeat_authorized: false,
        proof: proof(&snapshot).unwrap(),
        snapshot,
        key_sha256: "b".repeat(64),
        requested_at: AT.into(),
    };
    let mut workspace = store
        .get_workspace(&child.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let revision = workspace.revision;
    workspace.revision += 1;
    workspace.next_worktree_number += 1;
    store.save_workspace(revision, workspace).await.unwrap();
    assert!(matches!(
        store.admit_suspended_reopen(request.clone()).await,
        Err(SandboxStoreError::Conflict)
    ));
    let unchanged = row(&store, id).await;
    assert!(pair(&unchanged).unwrap().is_none());
    assert!(store.sandbox_events(id, 0, 10).await.unwrap().is_empty());
    assert_eq!(store.get_agent(&child.id).await.unwrap().unwrap(), child);

    request.snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    let parent = &request.snapshot.retained.sandbox;
    let policy = ResourcePolicyRecord {
        sandbox_id: parent.id.clone(),
        sandbox_created_at: parent.created_at.clone(),
        owner: ResourceOwner::Organization {
            subject: parent.owner.clone(),
        },
        organization_evidence: Some(OrganizationOwnershipEvidence {
            issuer: "synthetic-issuer".into(),
            organization: parent.owner.clone(),
            admitted_by: ResourceActor::Human {
                subject: SubjectId::new("fixture-manager"),
            },
            verified_at: AT.into(),
        }),
        revision: 1,
    };
    let policy = crate::store::resource_access::records::policy_document(&policy).unwrap();
    store.resource_policies.insert_one(&policy).await.unwrap();
    assert!(matches!(
        store.retained_suspended_reopen_snapshot(id).await,
        Err(SandboxStoreError::NotFound)
    ));
    assert!(matches!(
        store.admit_suspended_reopen(request.clone()).await,
        Err(SandboxStoreError::NotFound)
    ));
    assert_eq!(row(&store, id).await, unchanged);

    store
        .resource_policies
        .delete_one(doc! {"_id":id.as_str()})
        .await
        .unwrap();
    store.admit_suspended_reopen(request).await.unwrap();
    let admitted = row(&store, id).await;
    assert!(pair(&admitted).unwrap().is_some());
    store.resource_policies.insert_one(policy).await.unwrap();
    assert!(matches!(
        store.retained_reopen_replay(id).await,
        Err(SandboxStoreError::NotFound)
    ));
    assert_eq!(row(&store, id).await, admitted);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn competing_consents_settle_once_and_flag_rollback_keeps_only_exact_replay() {
    pinned(competing_consents_scenario).await
}

async fn competing_consents_scenario() {
    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_once", true).await;
    let id = &child.sandbox_id;
    let parent = store.get_sandbox(id).await.unwrap().unwrap();
    let old = parent.runtime.clone().unwrap();
    let owner = caller(parent.owner.clone());
    let verifier = Arc::new(Verifier {
        calls: AtomicUsize::new(0),
        arrivals: Some(tokio::sync::Barrier::new(2)),
    });
    let first = Arc::new(store);
    let later = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    later.install_sandbox_admission_routing_fixture().unwrap();
    let off = RetainedReopenService::new(later.clone(), verifier.clone(), false);
    assert!(matches!(
        off.request(&owner, id, parent.revision, "first-key", true)
            .await,
        Err(RetainedReopenError::Unavailable)
    ));
    let a = RetainedReopenService::new(first.clone(), verifier.clone(), false)
        .with_suspended_admission(true);
    let b =
        RetainedReopenService::new(later, verifier.clone(), false).with_suspended_admission(true);
    let (a, b) = tokio::join!(
        a.request(&owner, id, parent.revision, "first-key", true),
        b.request(&owner, id, parent.revision, "second-key", true)
    );
    let (accepted, key) = match (a, b) {
        (Ok(accepted), Err(RetainedReopenError::Conflict)) => (accepted, "first-key"),
        (Err(RetainedReopenError::Conflict), Ok(accepted)) => (accepted, "second-key"),
        other => panic!("exactly one consent must commit: {other:?}"),
    };
    let original = row(&first, id).await;
    assert_eq!(pair(&original).unwrap().unwrap().accepted, accepted);
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 2);
    assert_eq!(first.sandbox_events(id, 0, 20).await.unwrap().len(), 1);
    let admitted = first.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    assert!(admitted.runtime.is_none());
    assert_eq!(admitted.lifecycle.suspended_runtime.as_deref(), Some(&old));
    let current = first.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(current.status, AgentStatus::Paused);
    assert_eq!(
        current.conversation.conversation_id,
        child.conversation.conversation_id
    );
    assert!(current.conversation.active_turn.is_none());
    let logs = first.agent_log(&child.id, 0, 25).await.unwrap();
    assert!(logs
        .iter()
        .any(|row| matches!(row.kind, AgentLogKind::TurnInterrupted { turn_sequence: 3 })));
    assert!(logs.iter().any(|row| matches!(&row.kind,AgentLogKind::OwnerMessage {content} if content=="retained input fixture")));
    assert_eq!(
        off.request(&owner, id, parent.revision, key, true)
            .await
            .unwrap(),
        accepted
    );
    assert!(matches!(
        off.request(&owner, id, parent.revision + 1, key, true)
            .await,
        Err(RetainedReopenError::Conflict)
    ));
    assert!(matches!(
        off.request(&owner, id, parent.revision, "fresh-key", true)
            .await,
        Err(RetainedReopenError::StaleRequest)
    ));
    assert!(matches!(
        off.request(
            &caller(SubjectId::new("foreign-fixture")),
            id,
            parent.revision,
            key,
            true
        )
        .await,
        Err(RetainedReopenError::NotFound)
    ));
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 2);
    assert_eq!(row(&first, id).await, original);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_receipt_pair_survives_failed_revive_and_reconciliation() {
    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_predecessor", false).await;
    let id = &child.sandbox_id;
    let snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    let request = RetainedSuspendedReopenRequest {
        repeat_authorized: false,
        proof: proof(&snapshot).unwrap(),
        snapshot,
        key_sha256: "a".repeat(64),
        requested_at: AT.into(),
    };
    let original_parent = row(&store, id).await;
    let original_events = store.sandbox_events(id, 0, 10).await.unwrap();
    let original_log = store.agent_log(&child.id, 0, 100).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(matches!(
        apply(&store, &request, Ok(1), scope).await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(row(&store, id).await, original_parent);
    assert_eq!(
        store.get_agent(&child.id).await.unwrap().as_ref(),
        Some(&child)
    );
    assert_eq!(
        store.agent_log(&child.id, 0, 100).await.unwrap(),
        original_log
    );
    assert_eq!(
        store.sandbox_events(id, 0, 10).await.unwrap(),
        original_events
    );

    let admitted_at = store.sandbox_phases("failed").server_time_ms().await;
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let Applied::Commit(receipt, event, repeat) =
        apply(&store, &request, admitted_at, scope).await.unwrap()
    else {
        panic!("expected atomic settlement")
    };
    session.commit_transaction().await.unwrap();
    let time = session.operation_time().unwrap();
    assert!(!repeat);
    let committed = row(&store, id).await;
    assert_eq!(pair(&committed).unwrap().as_ref(), Some(receipt.as_ref()));

    let scope = TransactionScope::start(&mut session).await.unwrap();
    let unavailable_clock = Err(SandboxStoreError::Unavailable(
        "fixture admission clock".into(),
    ));
    let Applied::Replay(replayed) = apply(&store, &request, unavailable_clock, scope)
        .await
        .unwrap()
    else {
        panic!("expected the committed receipt without an admission clock")
    };
    session.abort_transaction().await.unwrap();
    assert_eq!(replayed, receipt.accepted);
    assert_eq!(row(&store, id).await, committed);
    assert_eq!(
        store.sandbox_events(id, 0, 10).await.unwrap().len(),
        original_events.len() + 1
    );

    for field in [FIELD, SUSPENDED_FIELD] {
        let mut half = committed.clone();
        half.remove(field);
        assert!(matches!(pair(&half), Err(SandboxStoreError::Corrupt(_))));
    }
    let mut conflicting = committed.clone();
    conflicting
        .get_document_mut(FIELD)
        .unwrap()
        .insert("receipt_sha256", "0".repeat(64));
    assert!(matches!(
        pair(&conflicting),
        Err(SandboxStoreError::Corrupt(_))
    ));

    save_failed_revival(&store, id).await;
    let failed = row(&store, id).await;
    assert_eq!(read_sandbox(&failed).unwrap().status, SandboxStatus::Failed);
    for field in [FIELD, SUSPENDED_FIELD] {
        assert_eq!(failed.get(field), committed.get(field));
    }
    reconcile(&store, &receipt, &event, time, repeat)
        .await
        .unwrap();
    let exact = store.admit_suspended_reopen(request.clone()).await.unwrap();
    assert_eq!(exact, receipt.accepted);
    // The predecessor's ordinary reader still refuses the suspended marker.
    assert!(matches!(
        transaction::read_receipt(&failed),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(row(&store, id).await, failed);
    assert_eq!(store.sandbox_events(id, 0, 10).await.unwrap().len(), 2);
    let control =
        super::super::mongo_fixtures::reopen_fixture(&store, "sbx_unmarked_control").await;
    assert!(store.admit_retained_reopen(control).await.is_ok());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_reopen_stamps_revive_routing_fields_for_discovery_and_takeover() {
    pinned(|| routing_fields_scenario(None)).await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_reopen_advances_a_durable_owner_epoch_for_discovery_and_takeover() {
    pinned(|| routing_fields_scenario(Some(1))).await
}

async fn routing_fields_scenario(durable: Option<u64>) {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, QuiescenceTarget};
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

    let (admitted_epoch, takeover_epoch) = owner_epochs(durable);
    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_routing", false).await;
    let id = &child.sandbox_id;
    let shard = sandbox_shard_id(id.as_str());
    let before = row(&store, id).await;
    assert!(!before.contains_key("shard_id"));
    assert!(!before.contains_key("owner_epoch"));
    store
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": {
                "op_retry_at_ms": 999_999_999_999_i64,
                "op_rollback_cause": "deadline_exceeded",
            } },
        )
        .await
        .unwrap();

    let snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    seed_durable_epoch(&client, &name, &snapshot.retained.sandbox, durable).await;
    let expected_claim = snapshot
        .retained
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap()
        .claim
        .clone()
        .unwrap();
    let request = RetainedSuspendedReopenRequest {
        repeat_authorized: false,
        proof: proof(&snapshot).unwrap(),
        snapshot,
        key_sha256: "d".repeat(64),
        requested_at: AT.into(),
    };
    let accepted = store.admit_suspended_reopen(request).await.unwrap();
    let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
    let persisted = row(&reader, id).await;
    let reviving = reader.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(persisted.get_i32("shard_id").unwrap(), i32::from(shard));
    assert_eq!(
        persisted.get("owner_epoch"),
        Some(&stored_epoch(admitted_epoch))
    );
    assert_eq!(persisted.get_i64("op_attempt").unwrap(), 0);
    assert!(persisted.get_document("op_quiescence_target").is_ok());
    assert!(!persisted.contains_key("op_retry_at_ms"));
    assert!(!persisted.contains_key("op_rollback_cause"));
    assert_eq!(
        reader
            .retained_reopen_replay(id)
            .await
            .unwrap()
            .unwrap()
            .accepted,
        accepted
    );

    let ctx = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .expect("suspended reopen row must read back as an admitted Revive operation");
    assert_eq!(ctx.owner_epoch, admitted_epoch);
    assert_eq!(ctx.attempt, 0);
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(ctx.lease.op_id, accepted.operation_id);
    assert_eq!(Some(&ctx.lease), reviving.in_flight_operation());
    assert_eq!(
        ctx.runtime_generation,
        reviving.lifecycle.runtime_generation_high_water
    );
    match &ctx.quiescence_target {
        QuiescenceTarget::Allocation {
            allocation_id,
            claim,
            controller,
        } => {
            assert_eq!(allocation_id, id.as_str());
            let claim = claim.as_ref().expect("native suspended reopen keeps claim");
            assert_eq!(claim.uid, expected_claim.uid);
            assert_eq!(claim.resource_version, expected_claim.resource_version);
            assert!(controller.is_none());
        }
        other => panic!("unexpected quiescence target: {other:?}"),
    }
    assert!(reader
        .read_retained_revive_inputs(&ctx)
        .await
        .unwrap()
        .is_some());

    let buckets = [shard];
    let owner_scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now_ms = reader
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let due = reader
        .due_sandbox_operations(&owner_scope, now_ms, None, 10)
        .await
        .unwrap();
    assert_eq!(due.candidates.len(), 1);
    assert_eq!(due.candidates[0].id, *id);
    assert_eq!(due.candidates[0].shard_id, shard);

    // Expire the admitted lease and prove both incumbent reacquisition at the
    // admitted epoch and cross-member takeover succeed through the numbered worker.
    reader
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": { "op_lease.lease_until_ms": now_ms - 1 } },
        )
        .await
        .unwrap();
    let expired_ctx = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(reacquired) = reader
        .sandbox_phases("reviving")
        .claim_expired_operation(
            &expired_ctx,
            &expired_ctx.lease.owner_member,
            expired_ctx.owner_epoch,
        )
        .await
        .unwrap()
    else {
        panic!("expired suspended reopen Revive must allow incumbent reacquisition");
    };
    assert_eq!(reacquired.owner_epoch, admitted_epoch);
    assert_eq!(
        reacquired.lease.owner_member,
        expired_ctx.lease.owner_member
    );
    assert_eq!(reacquired.lease.op_fence, expired_ctx.lease.op_fence + 1);

    let takeover_now = reader
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    reader
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": { "op_lease.lease_until_ms": takeover_now - 1 } },
        )
        .await
        .unwrap();
    let expired_again = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let successor_scope = WorkScope {
        member_instance_id: "fixture-successor",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 2,
    };
    let due_for_takeover = reader
        .due_sandbox_operations(&successor_scope, takeover_now, None, 10)
        .await
        .unwrap();
    assert_eq!(due_for_takeover.candidates.len(), 1);
    assert_eq!(due_for_takeover.candidates[0].id, *id);

    let Confirmed::Applied(successor) = reader
        .sandbox_phases("reviving")
        .claim_expired_operation(
            &expired_again,
            "fixture-successor",
            expired_again.owner_epoch + 1,
        )
        .await
        .unwrap()
    else {
        panic!("expired suspended reopen Revive must be take-over-able");
    };
    assert_eq!(successor.owner_epoch, takeover_epoch);
    assert_eq!(
        row(&reader, id).await.get("owner_epoch"),
        Some(&stored_epoch(takeover_epoch))
    );
    assert_eq!(successor.lease.owner_member, "fixture-successor");
    assert_eq!(successor.lease.op_fence, expired_again.lease.op_fence + 1);

    // A repeat suspended reopen after a failed revival preserves monotonic owner_epoch and shard_id.
    save_failed_revival(&store, id).await;
    let failed_parent = reader.get_sandbox(id).await.unwrap().unwrap();
    let generation = failed_parent.runtime.unwrap().provision_generation.unwrap();
    let child = reader.get_agent(&child.id).await.unwrap().unwrap();
    let _ = set_live_child(&store, child, generation, false).await;
    let repeat_snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    let repeat_request = RetainedSuspendedReopenRequest {
        repeat_authorized: true,
        proof: proof(&repeat_snapshot).unwrap(),
        snapshot: repeat_snapshot,
        key_sha256: "e".repeat(64),
        requested_at: AT.into(),
    };
    let repeat_accepted = store.admit_suspended_reopen(repeat_request).await.unwrap();
    let repeat_ctx = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .expect("repeat suspended reopen must read back cleanly");
    assert_eq!(repeat_ctx.owner_epoch, takeover_epoch);
    assert_eq!(repeat_ctx.lease.op_id, repeat_accepted.operation_id);
    assert_eq!(repeat_ctx.lease.op_fence, successor.lease.op_fence + 1);
    let repeat_scope = WorkScope {
        member_instance_id: &repeat_ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let repeat_now = reader
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let repeat_due = reader
        .due_sandbox_operations(&repeat_scope, repeat_now, None, 10)
        .await
        .unwrap();
    assert_eq!(repeat_due.candidates.len(), 1);
    assert_eq!(repeat_due.candidates[0].id, *id);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_reopen_advances_runtime_generation_for_provider_readback_and_resume() {
    pinned(|| provider_readback_scenario(None)).await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn suspended_reopen_advances_a_durable_owner_epoch_for_provider_readback_and_resume() {
    pinned(|| provider_readback_scenario(Some(1))).await
}

async fn provider_readback_scenario(durable: Option<u64>) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let (admitted_epoch, takeover_epoch) = owner_epochs(durable);
    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_provider_readback", false).await;
    let id = &child.sandbox_id;
    let shard = sandbox_shard_id(id.as_str());
    let before = row(&store, id).await;
    assert!(!before.contains_key("shard_id"));
    assert!(!before.contains_key("owner_epoch"));

    let snapshot = store.retained_suspended_reopen_snapshot(id).await.unwrap();
    seed_durable_epoch(&client, &name, &snapshot.retained.sandbox, durable).await;
    let source = snapshot.retained.sandbox.runtime.clone().unwrap();
    let source_generation = source.provision_generation.unwrap();
    let controller_uid = snapshot
        .retained
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap()
        .sandbox_uid
        .clone();
    let request = RetainedSuspendedReopenRequest {
        repeat_authorized: false,
        proof: proof(&snapshot).unwrap(),
        snapshot,
        key_sha256: "f".repeat(64),
        requested_at: AT.into(),
    };
    let accepted = store.admit_suspended_reopen(request).await.unwrap();

    let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
    let persisted = row(&reader, id).await;
    let reviving = reader.get_sandbox(id).await.unwrap().unwrap();
    let expected_generation = source_generation + 2;
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert!(reviving.runtime.is_none());
    assert_eq!(
        reviving.retained_home_recovery().unwrap().source_generation,
        source_generation
    );

    let ctx = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .expect("admitted suspended reopen must read back cleanly");
    assert_eq!(ctx.owner_epoch, admitted_epoch);
    assert_eq!(
        persisted.get("owner_epoch"),
        Some(&stored_epoch(admitted_epoch))
    );
    assert_eq!(ctx.lease.op_id, accepted.operation_id);

    let buckets = [shard];
    let now_ms = reader
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let owner_scope = WorkScope {
        member_instance_id: &ctx.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let due = reader
        .due_sandbox_operations(&owner_scope, now_ms, None, 10)
        .await
        .unwrap();
    assert_eq!(due.candidates.len(), 1);
    assert_eq!(due.candidates[0].id, *id);

    // Read the source under the new custody before asserting its generation.
    // The persisted source generation must be older than the current runtime generation.
    let unlaunched = reader
        .read_revive_unlaunched_source(&ctx)
        .await
        .unwrap()
        .expect("provider readback must accept strictly newer runtime_generation");
    assert_eq!(unlaunched, reviving);
    assert_eq!(ctx.runtime_generation, expected_generation);
    assert_eq!(
        reviving.lifecycle.runtime_generation_high_water,
        expected_generation
    );
    assert_eq!(
        persisted.get_i64("runtime_generation").unwrap(),
        i64::try_from(expected_generation).unwrap()
    );
    let inputs = reader
        .read_retained_revive_inputs(&ctx)
        .await
        .unwrap()
        .expect("retained revive inputs must read back cleanly");
    assert_eq!(inputs.sandbox, reviving);
    assert_eq!(inputs.slots.len(), 1);
    assert_eq!(
        inputs.slots[0].0.conversation.runtime_generation,
        Some(source_generation + 1)
    );
    assert!(inputs.slots[0].0.conversation.runtime_generation.unwrap() < ctx.runtime_generation);

    // Expire lease, take over on a successor member, then run provider readback and Resume permit.
    reader
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": { "op_lease.lease_until_ms": now_ms - 1 } },
        )
        .await
        .unwrap();
    let expired_ctx = reader
        .read_admitted_sandbox_operation(id, shard)
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(successor) = reader
        .sandbox_phases("reviving")
        .claim_expired_operation(
            &expired_ctx,
            "fixture-successor",
            expired_ctx.owner_epoch + 1,
        )
        .await
        .unwrap()
    else {
        panic!("successor takeover must succeed");
    };
    assert_eq!(successor.owner_epoch, takeover_epoch);
    assert_eq!(successor.runtime_generation, expected_generation);

    let after_takeover = reader
        .read_revive_unlaunched_source(&successor)
        .await
        .unwrap()
        .expect("provider readback at readback.rs:86 must pass after takeover");
    let permit = RuntimeTransitionPermit {
        operation_id: successor
            .keys()
            .supervisor_operation_key("revive.resume")
            .to_string(),
        action: RuntimeTransitionAction::Resume,
        runtime: RuntimeHandle::new(source.runtime_id.clone()),
        generation: source_generation,
        controller_uid,
        resource_version: "rv-suspended-resume-1".into(),
    };
    assert_eq!(
        reader
            .retained_transition_permit(&successor, &after_takeover, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Applied(Some(permit.clone()))
    );
    assert_eq!(
        reader.read_revive_resume_replay(&successor).await.unwrap(),
        Some(permit)
    );
    assert!(reader
        .read_revive_unlaunched_source(&successor)
        .await
        .unwrap()
        .is_none());

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_suspended_recovery() {
    use crate::dependency_test_support::owner_epoch_contract::{
        assert_replacement_authorized, bind_admitted_replacement, owner, replacement,
        seed_owner_epoch,
    };

    let (client, name, store) = database().await;
    let child = live(&store, "sbx_suspended_owner_epoch", false).await;
    let snapshot = store
        .retained_suspended_reopen_snapshot(&child.sandbox_id)
        .await
        .unwrap();
    let before = snapshot.retained.sandbox.clone();
    seed_owner_epoch(&client, &name, &before, 7).await;
    let accepted = store
        .admit_suspended_reopen(RetainedSuspendedReopenRequest {
            repeat_authorized: false,
            proof: proof(&snapshot).unwrap(),
            snapshot,
            key_sha256: "f".repeat(64),
            requested_at: AT.into(),
        })
        .await
        .unwrap();
    let operation = store
        .read_admitted_sandbox_operation(&before.id, sandbox_shard_id(before.id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(operation.lease.op_id, accepted.operation_id);
    let previous = owner(
        &before,
        &operation.lease.owner_member,
        7,
        before.runtime.as_ref().unwrap(),
    );
    assert!(operation.runtime_generation > previous.runtime.generation);
    let mut next = replacement(
        &previous,
        operation.owner_epoch,
        operation.runtime_generation,
    );
    next.runtime.boot_id = "c".repeat(32);
    let next = bind_admitted_replacement(
        &store,
        &operation,
        before.runtime.as_ref().unwrap(),
        &previous,
        next,
    )
    .await;
    client.database(&name).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}
