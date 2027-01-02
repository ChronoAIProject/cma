use super::*;
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{AgentRestartRequest, AgentRestartSource, AgentRuntimeLineage},
    AgentEffect, RuntimeBinding, SandboxHome,
};
use layer2_core::{Authorization, Caller, Capability, OperationClaim};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
use std::time::{Duration, SystemTime};

mod admission_observations;
mod cancellation;
pub(in crate::store::sandbox_mongo_integration_tests) mod first_message_stop;
mod pin_tests;
mod publication_tests;
mod reservation_tests;
mod retiring_runtime;
mod retiring_runtime_capture;
mod retiring_runtime_missing;
mod retiring_runtime_non_native;
mod retiring_runtime_non_native_delete;
mod rollback;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_restart_admission_reserves_one_slot_and_replays_after_supersession() {
    let (client, name) = database("owner_restart_admission").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let first = request(&stopped, &source, "first-restart", [1; 32]);
    let competing = request(&stopped, &source, "second-restart", [1; 32]);
    let mut stale = first.clone();
    stale
        .observed_process
        .as_mut()
        .unwrap()
        .stop
        .runtime
        .boot_id = "b".repeat(32);
    assert_eq!(
        store.schedule_agent_restart(stale).await,
        Err(AgentControlStoreError::Conflict)
    );

    let (left, right) = tokio::join!(
        store.schedule_agent_restart(first.clone()),
        store.schedule_agent_restart(competing.clone()),
    );
    let (accepted, mut replay) = match (left, right) {
        (Ok(accepted), Err(AgentControlStoreError::Conflict)) => (accepted, first),
        (Err(AgentControlStoreError::Conflict), Ok(accepted)) => (accepted, competing),
        outcomes => panic!("one restart must win the Agent CAS: {outcomes:?}"),
    };
    assert_eq!(accepted.source.as_ref(), Some(&source));
    assert_eq!(accepted.next_incarnation, 2);
    let starting = store.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(starting.status, AgentStatus::Restarting);
    let lease = starting.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(lease.op_id, accepted.operation_id);
    assert_eq!(lease.op_fence, starting.operation_fence());
    assert_eq!(starting.revision, stopped.revision + 1);
    assert_eq!(starting.conversation, stopped.conversation);
    assert_eq!(starting.worktree_id, stopped.worktree_id);
    assert_eq!(starting.ready_at, stopped.ready_at);
    let row = store
        .agents
        .find_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "restarting");
    assert_eq!(
        mongodb::bson::deserialize_from_document::<layer2_core::sandbox::lifecycle::ActiveOpLease>(
            row.get_document("op_lease").unwrap().clone()
        )
        .unwrap(),
        *lease
    );
    assert!(row.get(STOP_RECEIPT_FIELD).is_none());
    assert!(read_control_receipts(&row, &starting).is_ok());
    let settled_lease = lease.clone();
    let mut ready_again = starting;
    ready_again.work.settle(TWO_MINUTES.into());
    ready_again.conversation.runtime_generation = Some(2);
    ready_again
        .transition(AgentStatus::Ready, TWO_MINUTES.into(), None)
        .unwrap();
    replace_agent_fixture(&store, &ready_again).await;
    store
        .agents
        .update_one(
            doc! {"_id": ready_again.id.as_str()},
            doc! {
                "$set": {"agent_settled_operation": {"operation_id": &settled_lease.op_id, "op_fence": i64::try_from(settled_lease.op_fence).unwrap(), "observation_generation": i64::try_from(ready_again.revision).unwrap()}},
                "$unset": {"control_restart_active_v1": ""},
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_agent(&ready_again.id).await.unwrap().as_ref(),
        Some(&ready_again)
    );
    replay.target = AgentControlTarget::from(&ready_again);
    replay.observed_process = None;
    assert_eq!(
        store.schedule_agent_restart(replay.clone()).await.unwrap(),
        accepted
    );

    let mut foreign = replay.clone();
    foreign.caller.subject = SubjectId("different-owner".into());
    assert_eq!(
        store.schedule_agent_restart(foreign).await,
        Err(AgentControlStoreError::NotFound)
    );
    let mut revoked = replay.clone();
    revoked.caller.authorization = Authorization::none();
    assert_eq!(
        store.schedule_agent_restart(revoked).await,
        Err(AgentControlStoreError::NotFound)
    );
    let mut conflict = replay.clone();
    conflict.claim = request(&ready_again, &source, replay.claim.key(), [2; 32]).claim;
    assert_eq!(
        store.schedule_agent_restart(conflict).await,
        Err(AgentControlStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&ready_again.id).await.unwrap(),
        Some(ready_again)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_restart_admission_respects_the_shared_creation_capacity() {
    use futures_util::TryStreamExt as _;
    let (client, name) = database("owner_restart_capacity").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, mut source) = stopped_agent(&store).await;
    let mut parent = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    parent.limits.max_agents_per_workspace = 1;
    parent.profile.content.max_agents_per_workspace = 1;
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    parent.revision += 1;
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    source.sandbox_revision = parent.revision;
    let mut workspace = store
        .get_workspace(&stopped.workspace_id)
        .await
        .unwrap()
        .unwrap();
    // The fixture inserted wt-1 directly, without advancing the allocator.
    workspace.next_worktree_number = 2;
    workspace.revision += 1;
    store
        .workspaces
        .update_one(
            doc! {"_id": workspace.id.as_str()},
            doc! {"$set": crate::store::workspaces::workspace_replacement_fields(&workspace).unwrap()},
        )
        .await
        .unwrap();
    source.workspace_revision = workspace.revision;
    let fresh_creation = AgentAdmission {
        binding: None,
        created_by: None,
        owner: stopped.owner.clone(),
        workspace_id: stopped.workspace_id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile: stopped.profile.clone(),
        capabilities: stopped.capabilities.clone(),
        title: None,
        first_message: None,
        origin: AgentOrigin::Manual,
        creation_key: "competing-creation".into(),
        event_at: TWO_MINUTES.into(),
    };

    // Validate ordinary creation in the same initial state, then roll it back
    // before racing the two admissions for the remaining slot.
    let mut session = client.start_session().await.unwrap();
    let mut scope =
        crate::store::agent_log_segments::transaction_scope::TransactionScope::start(&mut session)
            .await
            .unwrap();
    let control = crate::store::agent_log_segments::admission::apply(
        &store,
        &fresh_creation,
        false,
        None,
        &mut scope,
    )
    .await;
    assert!(matches!(
        control,
        Ok(crate::store::agent_admission_records::AdmissionReceipt::Created(_))
    ));
    scope.release().abort_transaction().await.unwrap();

    let fresh_id = fresh_creation.agent_id.clone();
    let (restarted, created) = tokio::join!(
        store.schedule_agent_restart(request(&stopped, &source, "restart", [3; 32])),
        store.admit_agent(fresh_creation),
    );
    let (restart_status, created_status, winner) = match (restarted, created) {
        (Ok(_), Err(SandboxStoreError::AgentLimitReached { limit: 1, live: 1 })) => {
            (AgentStatus::Restarting, None, &stopped.id)
        }
        (
            Err(
                AgentControlStoreError::Conflict
                | AgentControlStoreError::LimitReached { limit: 1, live: 1 },
            ),
            Ok(_),
        ) => {
            source.sandbox_revision = store
                .get_sandbox(&parent.id)
                .await
                .unwrap()
                .unwrap()
                .revision;
            source.workspace_revision = store
                .get_workspace(&stopped.workspace_id)
                .await
                .unwrap()
                .unwrap()
                .revision;
            assert_eq!(
                store
                    .schedule_agent_restart(request(&stopped, &source, "restart", [3; 32]))
                    .await,
                Err(AgentControlStoreError::LimitReached { limit: 1, live: 1 }),
            );
            (AgentStatus::Stopped, Some(AgentStatus::Starting), &fresh_id)
        }
        (restarted, created) => panic!(
            "expected exactly one live slot reservation, restart {restarted:?}, create: {created:?}"
        ),
    };
    let persisted_restart = store.get_agent(&stopped.id).await.unwrap().unwrap();
    let persisted_creation = store.get_agent(&fresh_id).await.unwrap();
    assert_eq!(persisted_restart.status, restart_status);
    assert_eq!(persisted_creation.map(|agent| agent.status), created_status);
    let filter = doc! {
        "workspace_id": stopped.workspace_id.as_str(),
        "status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused", "restarting"]},
    };
    let mut live = store.agents.find(filter).await.unwrap();
    let row = live.try_next().await.unwrap().unwrap();
    assert_eq!(row.get_str("_id").unwrap(), winner.as_str());
    assert!(live.try_next().await.unwrap().is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_restart_dispatch_is_durable_and_cannot_be_retargeted() {
    use layer2_core::sandbox::store::AgentRestartDispatch;
    use layer3_adapter::{AgentOpenRequest, AgentProcessAction};

    let (client, name) = database("owner_restart_dispatch").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let now = SystemTime::now();
    let timestamp = layer2_core::rfc3339_at(now);
    let mut restart = request(&stopped, &source, "dispatch", [1; 32]);
    restart.requested_at.clone_from(&timestamp);
    let accepted = store.schedule_agent_restart(restart).await.unwrap();
    let claimed = cancellation::claim_restart(&store, &stopped, "restart-worker", 1, now).await;
    let work = store.agent_restart_work(&claimed).await.unwrap();
    assert_eq!(work.acceptance, accepted);
    assert!(work.dispatched_open.is_none());
    let sandbox = store
        .get_sandbox(&claimed.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, &sandbox, &worktree),
        Some(source.conversation_id.clone()),
    );
    let dispatch = AgentRestartDispatch {
        claimed: claimed.clone(),
        work,
        open,
        dispatched_at: timestamp,
    };
    let mut retargeted = dispatch.clone();
    retargeted.open.resume_conversation = Some("replacement-conversation".into());
    retargeted.open.request_sha256 = retargeted.open.computed_sha256();
    assert_eq!(
        store.prepare_agent_restart_dispatch(retargeted).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));

    let armed = store
        .prepare_agent_restart_dispatch(dispatch.clone())
        .await
        .unwrap();
    let recorded = store.agent_restart_work(&armed).await.unwrap();
    assert_eq!(recorded.acceptance, accepted);
    assert_eq!(recorded.dispatched_open.as_ref(), Some(&dispatch.open));
    assert_eq!(armed.status, AgentStatus::Restarting);
    let lease = armed.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(lease.op_id, accepted.operation_id);
    assert_eq!(Some(lease), dispatch.claimed.operation_lease());
    let [pending] = armed.work.cleanup_debt.as_slice() else {
        panic!("exact successor Open must own cleanup coverage");
    };
    assert_eq!(pending.operation_id, dispatch.open.operation_id);
    assert!(armed.work.receipts.iter().all(|receipt| !matches!(
        receipt.effect,
        AgentEffect::OpenConversation | AgentEffect::CloseProcess
    )));
    assert_eq!(
        store.prepare_agent_restart_dispatch(dispatch.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    let replay = AgentRestartDispatch {
        claimed: armed.clone(),
        work: recorded,
        ..dispatch
    };
    assert_eq!(
        store
            .prepare_agent_restart_dispatch(replay.clone())
            .await
            .unwrap(),
        armed
    );
    rollback::exercise_dispatched_teardown(&store, &stopped, replay, &accepted).await;
    client.database(&name).drop().await.unwrap();
}

fn request(
    agent: &Agent,
    source: &AgentRestartSource,
    key: &str,
    fingerprint: [u8; 32],
) -> AgentRestartRequest {
    AgentRestartRequest {
        target: AgentControlTarget::from(agent),
        caller: Caller::new(
            agent.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        claim: OperationClaim::new(
            agent.owner.clone(),
            format!("agent:owner-restart:{}", agent.id),
            key,
            fingerprint,
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        ),
        observed_process: Some(source.clone()),
        requested_at: TWO_MINUTES.into(),
    }
}

async fn stopped_agent(store: &MongoSandboxStore) -> (Agent, AgentRestartSource) {
    let ready = ready_conversation_fixture(store, "restart-admission").await;
    stop_fixture(store, ready).await
}

async fn stop_fixture(store: &MongoSandboxStore, ready: Agent) -> (Agent, AgentRestartSource) {
    stop_fixture_at(store, ready, NOW, MINUTE).await
}

pub(in crate::store::sandbox_mongo_integration_tests) async fn stop_fixture_at(
    store: &MongoSandboxStore,
    ready: Agent,
    requested_at: &str,
    stopped_at: &str,
) -> (Agent, AgentRestartSource) {
    let mut sandbox = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "retained-home".into(),
        storage_generation: "retained-generation".into(),
    })
    .unwrap();
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "test-runtime".into(),
        runtime_version: "test-version".into(),
        provision_generation: Some(1),
        bound_at: requested_at.into(),
    });
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.revision += 1;
    store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&sandbox).unwrap()},
        )
        .await
        .unwrap();
    stop_fixture_on_parent(store, ready, &sandbox, requested_at, stopped_at).await
}

async fn stop_fixture_on_parent(
    store: &MongoSandboxStore,
    ready: Agent,
    sandbox: &Sandbox,
    requested_at: &str,
    stopped_at: &str,
) -> (Agent, AgentRestartSource) {
    let binding = sandbox.runtime.as_ref().unwrap();
    let runtime = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: binding.provision_generation.unwrap(),
        home_identity: sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap(),
        boot_id: binding.boot_id.clone().unwrap(),
    };
    let stopped = retiring_runtime_capture::settle_fixture_stop(
        store,
        ready,
        &runtime,
        requested_at,
        stopped_at,
    )
    .await;
    let workspace = store
        .get_workspace(&stopped.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let source = AgentRestartSource {
        qualified_runtime: None,
        conversation_id: stopped.conversation.conversation_id.clone().unwrap(),
        stop: store
            .read_owner_stop_acknowledgement(&stopped)
            .await
            .unwrap()
            .unwrap()
            .stop,
        worktree_revision: worktree.revision,
        workspace_revision: workspace.revision,
        sandbox_revision: sandbox.revision,
    };
    (stopped, source)
}
