use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use futures_util::future::LocalBoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use mongodb::options::ReadConcern;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_atomic_lifecycle_claim_is_exclusive_replayable_and_preserves_authority() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = record
        .payload
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .clone();
    assert!(exact_claim_authority(&store, &request).await);
    let mut foreign = request.clone();
    foreign.pool.uid = "replacement".into();
    assert!(!exact_claim_authority(&store, &foreign).await);
    let a = admission(&store, &plan, "owner-a", "a").await;
    let b = admission(&store, &plan, "owner-b", "b").await;
    let (ra, rb) = tokio::join!(
        admit_at(&store, a.clone(), NOW),
        admit_at(&store, b.clone(), NOW)
    );
    let (created_a, created_b) = match (ra.unwrap(), rb.unwrap()) {
        (SandboxAdmissionResult::Created(a), SandboxAdmissionResult::Created(b)) => (a, b),
        _ => panic!("both fresh"),
    };
    assert_ne!(created_a.id, created_b.id);
    let (warm, request) = if created_a.runtime.is_some() {
        (created_a, a)
    } else {
        (created_b, b)
    };
    assert_eq!(warm.id, record.payload.id);
    let warm_fence = ready_receiver_token(&record).get_i64("fence").unwrap() as u64;
    let owned_lease = warm.operation_lease().expect("prepared Create authority");
    assert_eq!(owned_lease.op_fence, warm_fence + 1);
    assert_eq!(owned_lease.originating_fence(), owned_lease.op_fence);
    assert_eq!(warm.owner, request.sandbox.owner);
    assert_eq!(warm.profile, request.sandbox.profile);
    assert!(!warm.credential.delivered);
    assert!(warm.credential.current.is_none());
    assert!(
        !exact_claim_authority(
            &store,
            &record
                .payload
                .home
                .as_ref()
                .unwrap()
                .native_pool
                .as_ref()
                .unwrap()
                .request
        )
        .await
    );

    assert_eq!(
        store.get_sandbox(&warm.id).await.unwrap().unwrap(),
        warm,
        "fresh owned authority follows Claimed read"
    );
    let SandboxAdmissionResult::Existing(replay) = admit_at(&store, request, NOW).await.unwrap()
    else {
        panic!("same operation replays")
    };
    assert_eq!(replay, warm);
    assert_eq!(
        records(&store)
            .await
            .iter()
            .filter(|r| r.ownership.is_some())
            .count(),
        1
    );
    assert!(store
        .consumed_native_prepared_for_sandbox(&warm.id)
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_takeover_preserves_custody_in_both_phases() {
    prepared_takeover_scenario().await;
}

fn prepared_takeover_scenario() -> LocalBoxFuture<'static, ()> {
    Box::pin(prepared_takeover())
}

async fn prepared_takeover() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "takeover").await;
    let SandboxAdmissionResult::Created(parent) = admit_at(&store, request, NOW).await.unwrap()
    else {
        panic!("expected a fresh Prepared Sandbox");
    };
    assert_eq!(parent.id, record.payload.id);
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let admitted = store
        .read_admitted_sandbox_operation(&parent.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    assert_eq!(admitted.lease.phase, OpExecPhase::Executing);
    assert!(admitted.owner_epoch > 0);

    let mut executing = claim_and_read_prepared_successor(&store, admitted, "next-executing").await;
    let phases = store.sandbox_phases("provisioning");
    assert_eq!(
        phases
            .mark_fencing_rollback(&executing, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused)
    );
    executing.lease.phase = OpExecPhase::FencingRollback;
    let rollback = claim_and_read_prepared_successor(&store, executing, "next-rollback").await;
    assert_eq!(
        phases.mark_fencing_rollback(&rollback, None).await.unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused)
    );
    client.database(&name).drop().await.unwrap();
}

async fn claim_and_read_prepared_successor(
    store: &MongoSandboxStore,
    mut previous: OperationContext,
    member: &str,
) -> OperationContext {
    let phases = store.sandbox_phases("provisioning");
    // Set expiry using the fixture's server clock so takeover needs no sleep.
    let before = phases.server_time_ms().await.unwrap();
    previous.lease.lease_until_ms = before - 1;
    let id = doc! { "_id": previous.sandbox_id.as_str() };
    assert_eq!(
        store
            .sandboxes
            .update_one(
                id.clone(),
                doc! { "$set": { "op_lease.lease_until_ms": previous.lease.lease_until_ms } },
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let mut expected_row = store.sandboxes.find_one(id.clone()).await.unwrap().unwrap();
    let epoch = previous.owner_epoch + 1;
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&previous, member, epoch)
        .await
        .unwrap()
    else {
        panic!("an expired Prepared claim must grant one successor");
    };
    let lease_duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    let granted_at = successor.lease.lease_until_ms - lease_duration;
    assert!(granted_at >= before);
    assert!(granted_at <= phases.server_time_ms().await.unwrap());
    let next_fence = i64::try_from(previous.lease.op_fence + 1).unwrap();
    let origin = i64::try_from(previous.lease.originating_fence()).unwrap();
    let mut expected_lease = expected_row.get_document("op_lease").unwrap().clone();
    expected_lease.insert("op_fence", next_fence);
    expected_lease.insert("admitted_fence", origin);
    expected_lease.insert("owner_member", member);
    expected_lease.insert("lease_until_ms", successor.lease.lease_until_ms);
    let mut expected = previous.clone();
    expected.lease = mongodb::bson::deserialize_from_document(expected_lease.clone()).unwrap();
    expected.owner_epoch = epoch;
    assert_eq!(successor.quiescence_key(), previous.quiescence_key());
    assert_eq!(successor, expected);

    assert_eq!(
        phases
            .claim_expired_operation(&previous, member, epoch)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    let shard = layer2_core::sandbox_shard_id(expected.sandbox_id.as_str());
    assert_eq!(
        store
            .read_admitted_sandbox_operation(&expected.sandbox_id, shard)
            .await
            .unwrap(),
        Some(expected.clone())
    );
    expected_row.insert("owner_epoch", i64::try_from(epoch).unwrap());
    expected_row.insert("op_lease", expected_lease);
    assert_eq!(
        store
            .sandboxes
            .find_one(id)
            .read_concern(ReadConcern::majority())
            .await
            .unwrap(),
        Some(expected_row)
    );
    successor
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_adoption_request_creates_parent() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "adoption").await;
    let SandboxAdmissionResult::Created(parent) = admit_at(&store, request, NOW)
        .await
        .expect("production admission must accept the Prepared adoption request")
    else {
        panic!("Prepared adoption request must create a fresh Sandbox");
    };
    assert_eq!(parent.id, record.payload.id);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_adoption_waits_for_parent_and_tool_marker_requires_exact_receipt() {
    adoption_waits_for_parent_scenario().await;
}

/// Build the scenario in this synchronous frame and pin it on the heap, so the
/// libtest poll keeps only a pointer. Boxing inside an async caller would still
/// reserve the construction temporary in that caller's poll frame.
fn adoption_waits_for_parent_scenario() -> LocalBoxFuture<'static, ()> {
    Box::pin(adoption_waits_for_parent())
}

/// Each phase starts from its own synchronous constructor, so its poll frame
/// has returned before the next phase runs.
async fn adoption_waits_for_parent() {
    let RetainedParentSetup {
        client,
        name,
        store,
        plan,
        record,
        operation_id,
        parent,
    } = retained_parent_setup().await;
    let (input, parent) =
        prepared_workspace_admission(&store, plan, &record, operation_id, parent).await;
    let opened = prepared_agent_admission(&store, &record, input, parent).await;
    access_tool_marker_checks(client, name, store, opened).await;
}

struct RetainedParentSetup {
    client: mongodb::Client,
    name: String,
    store: MongoSandboxStore,
    plan: NativePreparedPlan,
    record: Record,
    operation_id: String,
    parent: Sandbox,
}

struct OpenedAgent {
    snapshot: layer2_core::sandbox::store::AgentProvenanceSnapshot,
    open: layer3_adapter::AgentOpenRequest,
    runtime: layer3_adapter::RuntimeHandle,
    encryption: crate::store::AuthEncryptionKey,
}

/// Target reconciliation, the Ready seed and the retained parent.
fn retained_parent_setup() -> LocalBoxFuture<'static, RetainedParentSetup> {
    Box::pin(retained_parent_setup_phase())
}

async fn retained_parent_setup_phase() -> RetainedParentSetup {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "adoption").await;
    let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
        unreachable!()
    };
    let parent = retained_parent(&store, request).await;
    RetainedParentSetup {
        client,
        name,
        store,
        plan,
        record,
        operation_id,
        parent,
    }
}

/// The retained parent's own transaction, built and pinned before it is polled.
fn retained_parent(
    store: &MongoSandboxStore,
    request: SandboxAdmission,
) -> LocalBoxFuture<'_, Sandbox> {
    Box::pin(admit_retained_prepared_parent(store, request))
}

/// Workspace admission, the expected initial `SandboxNotReady` Agent refusal,
/// then the parent credential and the Workspace and parent becoming ready.
fn prepared_workspace_admission<'a>(
    store: &'a MongoSandboxStore,
    plan: NativePreparedPlan,
    record: &'a Record,
    operation_id: String,
    parent: Sandbox,
) -> LocalBoxFuture<'a, (layer2_core::sandbox::store::AgentAdmission, Sandbox)> {
    Box::pin(prepared_workspace_admission_phase(
        store,
        plan,
        record,
        operation_id,
        parent,
    ))
}

async fn prepared_workspace_admission_phase(
    store: &MongoSandboxStore,
    plan: NativePreparedPlan,
    record: &Record,
    operation_id: String,
    parent: Sandbox,
) -> (layer2_core::sandbox::store::AgentAdmission, Sandbox) {
    let (_, profile) = actual_profiles(&plan);
    let mut candidate = crate::store::agent_access_fixtures::workspace(&parent, "prepared");
    candidate.profile = profile;
    candidate.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    candidate.name = "workspace".into();
    candidate.path = "/home/cma/workspace".into();
    candidate.status = WorkspaceStatus::Preparing;
    candidate.resolved_commit = None;
    candidate.ready_at = None;
    candidate.work = WorkspaceWorkState::new(NOW.into());
    let WorkspaceAdmissionResult::Created(mut workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: candidate,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: NOW.into(),
        })
        .await
        .unwrap()
    else {
        panic!("fresh workspace")
    };
    assert_eq!(workspace.id, record.payload.workspaces[0].id);
    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "prepared");
    input.profile.content = plan.warm.workspaces[0].agents[0].content.clone();
    input.profile.digest = content_digest(&input.profile.content).unwrap();
    input.origin = AgentOrigin::Lifecycle { operation_id };
    input.creation_key = format!("lifecycle:{}", content_digest(&input.origin).unwrap());
    assert!(matches!(
        store.admit_agent(input.clone()).await,
        Err(SandboxStoreError::SandboxNotReady)
    ));
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    assert!(workspace.profile_bootstrap_is_ready(&parent));

    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
    workspace.ready_at = Some(NOW.into());
    workspace.revision += 1;
    store
        .save_workspace(workspace.revision - 1, workspace.clone())
        .await
        .unwrap();
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.work.settle(NOW.into());
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    (input, parent)
}

/// Agent admission and replay, startup custody and the open request.
fn prepared_agent_admission<'a>(
    store: &'a MongoSandboxStore,
    record: &'a Record,
    input: layer2_core::sandbox::store::AgentAdmission,
    parent: Sandbox,
) -> LocalBoxFuture<'a, OpenedAgent> {
    Box::pin(prepared_agent_admission_phase(store, record, input, parent))
}

async fn prepared_agent_admission_phase(
    store: &MongoSandboxStore,
    record: &Record,
    input: layer2_core::sandbox::store::AgentAdmission,
    parent: Sandbox,
) -> OpenedAgent {
    use base64::Engine as _;
    let admitted = store.admit_agent(input.clone()).await.unwrap();
    let agent = admitted.creation().agent.clone();
    assert_eq!(agent.id, record.payload.workspaces[0].agents[0].id);
    assert_eq!(
        agent.work.warm_conversation_id.as_deref(),
        Some("prepared-session")
    );
    let admitted_agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let admission_lease = admitted_agent.operation_lease().unwrap();
    assert_eq!(
        admission_lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent
    );
    assert_eq!(admission_lease.op_fence, 1);
    assert_eq!(
        store.admit_agent(input).await.unwrap().creation().agent.id,
        agent.id
    );
    let agent = open_ready_fixture::seed_startup_custody(store, &agent, "prepared-worker", 2).await;
    let snapshot = store.agent_provenance_snapshot(&agent.id).await.unwrap();
    let open = layer3_adapter::AgentOpenRequest::new(
        format!("agent:{}:open:v1", agent.id),
        crate::sandbox::runtime_options(
            &agent,
            &parent,
            snapshot.resource.lineage.worktree.as_ref().unwrap(),
        ),
        None,
    );
    let runtime =
        layer3_adapter::RuntimeHandle(parent.runtime.as_ref().unwrap().runtime_id.clone());
    let encryption = crate::store::AuthEncryptionKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([9; 32]),
    )
    .unwrap();
    OpenedAgent {
        snapshot,
        open,
        runtime,
        encryption,
    }
}

/// Access-tool resolution and confirmation, then the exact-receipt marker checks.
fn access_tool_marker_checks(
    client: mongodb::Client,
    name: String,
    store: MongoSandboxStore,
    opened: OpenedAgent,
) -> LocalBoxFuture<'static, ()> {
    Box::pin(access_tool_marker_phase(client, name, store, opened))
}

async fn access_tool_marker_phase(
    client: mongodb::Client,
    name: String,
    store: MongoSandboxStore,
    opened: OpenedAgent,
) {
    use layer3_adapter::hosted::HostedAccessToolSource;
    let OpenedAgent {
        snapshot,
        open,
        runtime,
        encryption,
    } = opened;
    let store = std::sync::Arc::new(store);
    let source = crate::store::agent_access_tools::MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &encryption,
    )
    .unwrap();
    let binding = source.resolve(&runtime, &open, 2).await.unwrap().unwrap();
    assert!(source
        .confirm_open(&binding, "wrong-conversation")
        .await
        .is_err());
    source
        .confirm_open(&binding, "prepared-session")
        .await
        .unwrap();
    source
        .confirm_open(&binding, "prepared-session")
        .await
        .unwrap();
    // Independent recovery recomputes the ordinary retained receipt after successful handoff.
    let reopened = source.resolve(&runtime, &open, 2).await.unwrap().unwrap();
    assert_ne!(binding, reopened);
    source
        .confirm_open(&reopened, "prepared-session")
        .await
        .unwrap();
    let mut changed = snapshot.clone();
    changed
        .resource
        .lineage
        .agent
        .as_mut()
        .unwrap()
        .work
        .warm_conversation_id = Some("foreign".into());
    let mut session = client.start_session().await.unwrap();
    assert!(
        super::prepared_conversation(&store, &changed, &open, &mut session)
            .await
            .is_err()
    );
    changed = snapshot.clone();
    changed
        .resource
        .lineage
        .sandbox
        .runtime
        .as_mut()
        .unwrap()
        .boot_id = Some("c".repeat(32));
    assert!(
        super::prepared_conversation(&store, &changed, &open, &mut session)
            .await
            .unwrap()
            .is_none()
    );
    client.database(&name).drop().await.unwrap();
}

// A parent admitted before atomic child transfer can still have its original
// Prepared Workspace and Agent adopted by separate admissions.
pub(super) async fn admit_retained_prepared_parent(
    store: &MongoSandboxStore,
    request: SandboxAdmission,
) -> Sandbox {
    use crate::store::sandbox_admission::atomic_create::{
        create_admission_context, insert_create_with_guard,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use mongodb::bson::DateTime;

    let mut parent = request.sandbox;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let claim = super::super::claim_ready(store, &mut parent, NOW, &mut session).await;
    let Ok(super::super::ClaimOutcome::Claimed {
        warm_receiver_fence,
    }) = claim
    else {
        panic!("expected a fresh retained Prepared parent");
    };
    let admitted_at = DateTime::now();
    let context =
        create_admission_context(store, &parent, true, Some(warm_receiver_fence), admitted_at)
            .unwrap();
    let event = SandboxEvent {
        sandbox_id: parent.id.clone(),
        seq: 1,
        appended_at: request.event_at,
        kind: SandboxEventKind::Created,
    };
    let row = crate::store::sandboxes::admitted_sandbox_document(
        &parent,
        event.seq,
        &request.name,
        &request.admission_fingerprint,
    )
    .unwrap();
    assert!(insert_create_with_guard(
        store,
        &mut session,
        &parent,
        &context,
        row,
        Some(warm_receiver_fence),
        admitted_at.timestamp_millis(),
    )
    .await
    .is_ok());
    store
        .sandbox_events
        .insert_one(crate::store::sandbox_events::event_document(&event).unwrap())
        .session(&mut session)
        .await
        .unwrap();
    assert!(
        crate::store::sandbox_usage::lifecycle_event(store, &mut session, &event, None)
            .await
            .is_ok()
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    store.get_sandbox(&parent.id).await.unwrap().unwrap()
}
