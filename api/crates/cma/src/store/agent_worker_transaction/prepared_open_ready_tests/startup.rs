use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_startup_ready_wins_over_a_stale_pause_snapshot() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_native_startup_fixture;
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_mongo::{commit_transaction, is_transient, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentStartupPublication, SandboxEventStore};
    use layer2_core::sandbox::{AgentLogKind, SandboxEventKind, SandboxStatus};

    let (client, name, store, admission, command_id) =
        c3b_native_startup_fixture("startup_before_pause").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    let now = std::time::SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    let claim = store
        .claim_in(&scope, &candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup_ready_proof(&store, &claim).await;
    // Pin a real Pause transaction's snapshot before the independent Ready commit.
    let mut session = client.start_session().await.unwrap();
    let mut stale = TransactionScope::start(&mut session).await.unwrap();
    let parent_row = stale
        .find_one(&store.sandboxes, doc! {"_id": claim.sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_row.get_str("status").unwrap(), "active");
    let observed = stale
        .find_one(&store.agents, doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.get_str("status").unwrap(), "starting");

    let independent =
        mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
    let startup = MongoSandboxStore::open(&independent, &name).await.unwrap();
    assert_eq!(
        startup
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_eq!(
        startup
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    let ready = startup.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert!(ready.conversation.active_turn.is_none());
    assert!(ready.conversation.queued_messages.is_empty());
    assert!(ready.revision > u64::try_from(observed.get_i64("revision").unwrap()).unwrap());
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    let command_filter = doc! {"_id": command_id.as_str()};
    let ready_command = startup
        .agent_commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready_command.get_str("status").unwrap(), "queued");
    assert_eq!(
        ready_command.get_i64("startup_release_fence").unwrap(),
        i64::try_from(claim.lease.op_fence).unwrap()
    );
    let pause_at = layer2_core::now_rfc3339();
    let request = |cause| RetainedPause {
        operation_id: "fixture-pause-after-startup",
        owner_member: scope.member_instance_id,
        owner_epoch: 1,
        at: &pause_at,
        cause,
        notice: None,
    };

    let before = startup_pause_rows(&store, &claim).await;
    let refused = store
        .stage_retained_pause_with_agents(
            stale,
            &claim.sandbox,
            request(RetainedPauseCause::Manual),
        )
        .await;
    match refused {
        Err(ApplyError::Driver(error)) => assert!(is_transient(&error), "{error}"),
        Err(ApplyError::Domain(error)) => assert_eq!(error, SandboxStoreError::Conflict),
        Ok(_) => panic!("the stale Pause snapshot must refuse before committing"),
    }
    // MongoDB may already have aborted a transaction that hit a write conflict.
    let _ = session.abort_transaction().await;
    assert_eq!(startup_pause_rows(&store, &claim).await, before);
    assert_eq!(
        startup
            .agent_commands
            .find_one(command_filter.clone())
            .await
            .unwrap(),
        Some(ready_command)
    );

    let current = startup
        .get_sandbox(&claim.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    // This is the snapshot the cohort writer will use, after Ready committed.
    let fresh_agent = scope
        .find_one(&store.agents, doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::store::agents::read_agent(&fresh_agent).unwrap(),
        ready
    );
    let staged = store
        .stage_retained_pause_with_agents(
            scope,
            &current,
            request(RetainedPauseCause::Inactivity {
                eligible_at: &pause_at,
            }),
        )
        .await;
    let (session, pausing, lease) = match staged {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("fresh Pause admission: {error}"),
        Err(ApplyError::Driver(error)) => panic!("fresh Pause admission: {error}"),
    };
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(pausing.in_flight_operation(), Some(&lease));
    assert_eq!(
        startup.get_sandbox(&pausing.id).await.unwrap(),
        Some(pausing.clone())
    );
    let parked = startup.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(parked.revision, ready.revision + 1);
    assert_eq!(parked.work.next_fence, ready.work.next_fence + 1);
    assert_eq!(
        parked.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        parked.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );

    let parked_row = startup
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let parked_lease = parked_row.get_document("op_lease").unwrap();
    assert_eq!(
        parked_lease.get_i64("op_fence").unwrap(),
        i64::try_from(claim.lease.op_fence + 1).unwrap()
    );
    assert_eq!(parked_lease.get_str("op_id").unwrap(), lease.op_id.as_str());
    assert_eq!(parked_lease.get_str("op_kind").unwrap(), "pause_sandbox");
    let after = startup_pause_rows(&store, &claim).await;
    let pausing_row = after.0[0].as_ref().unwrap();
    assert_eq!(pausing_row.get_str("op_pause_cause").unwrap(), "inactivity");
    assert_eq!(
        pausing_row.get_str("op_pause_eligible_at").unwrap(),
        pause_at.as_str()
    );
    assert_eq!(
        startup
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::StaleFence
    );
    assert_eq!(startup_pause_rows(&store, &claim).await, after);
    let command = startup
        .agent_commands
        .find_one(command_filter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        i64::try_from(claim.lease.op_fence).unwrap()
    );
    let log = startup.agent_log(&agent.id, 0, 20).await.unwrap();
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Ready
                }
            ))
            .count(),
        1
    );
    assert!(log.iter().any(|entry| {
        entry.seq > ready.conversation.last_seq
            && entry.seq == parked.conversation.last_seq
            && matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Ready,
                    to: AgentStatus::Paused
                }
            )
    }));
    let events = startup.sandbox_events(&pausing.id, 0, 20).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(
        &event.kind,
        SandboxEventKind::AgentStatusChanged { agent_id, from: AgentStatus::Starting, to: AgentStatus::Ready }
            if agent_id == &agent.id
    )).count(), 1);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn assert_pause_fences_startup() {
    use super::prepared_open_ready::{parent_fence, verify_startup_source, StartupSource};
    use crate::store::agent_admission::mongo_integration_tests::c3b_native_startup_fixture;
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentWorkDiscovery, StartupWorkFilter, WorktreeStore,
    };

    let (client, name, store, admission, command_id) =
        c3b_native_startup_fixture("pause_startup").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let claim = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup_ready_proof(&store, &claim).await;
    let at = layer2_core::rfc3339_at(now);

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let verified = verify_startup_source(&store, &claim, &proof, &mut session)
        .await
        .unwrap();
    assert!(matches!(verified, StartupSource::Fresh(_)));
    session.abort_transaction().await.unwrap();

    let transaction_scope = TransactionScope::start(&mut session).await.unwrap();
    let (session, pausing, lease) = match store
        .stage_retained_pause_with_agents(
            transaction_scope,
            &claim.sandbox,
            RetainedPause {
                operation_id: "fixture-pause-startup",
                owner_member: scope.member_instance_id,
                owner_epoch: 1,
                at: &at,
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("owner pause admission: {error}"),
        Err(ApplyError::Driver(error)) => panic!("owner pause admission: {error}"),
    };
    assert!(matches!(
        commit_transaction(session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(pausing.status, layer2_core::sandbox::SandboxStatus::Pausing);
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pausing.in_flight_operation(), Some(&lease));
    assert!(claim.sandbox.lifecycle.home.is_some());
    assert_eq!(pausing.lifecycle.home, claim.sandbox.lifecycle.home);
    let paused = store.get_sandbox(&claim.sandbox.id).await.unwrap().unwrap();
    assert_eq!(paused, pausing);
    let before = startup_pause_rows(&store, &claim).await;

    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(startup_pause_rows(&store, &claim).await, before);
    let mut refreshed = claim.clone();
    refreshed.sandbox = paused.clone();
    refreshed.sandbox_fence = parent_fence(before.0[0].as_ref().unwrap()).unwrap();
    assert_eq!(
        store
            .publish_startup_ready(&refreshed, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(startup_pause_rows(&store, &claim).await, before);
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(paused));
    assert_eq!(
        store.get_agent(&claim.agent.id).await.unwrap(),
        Some(claim.agent)
    );
    assert_eq!(
        store.get_worktree(&claim.worktree.id).await.unwrap(),
        Some(claim.worktree)
    );
    let command = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "pending_startup");
    assert!(!command.contains_key("startup_release_fence"));
    client.database(&name).drop().await.unwrap();
}

async fn startup_pause_rows(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
) -> (Vec<Option<Document>>, u64, u64) {
    let mut rows = Vec::new();
    for (collection, id) in [
        (&store.sandboxes, claim.sandbox.id.as_str()),
        (&store.workspaces, claim.workspace.id.as_str()),
        (&store.worktrees, claim.worktree.id.as_str()),
        (&store.native_prepared, claim.sandbox.id.as_str()),
        (&store.agents, claim.agent.id.as_str()),
    ] {
        rows.push(collection.find_one(doc! {"_id": id}).await.unwrap());
    }
    let log = store
        .agent_log
        .count_documents(doc! {"agent_id": claim.agent.id.as_str()})
        .await
        .unwrap();
    let events = store
        .sandbox_events
        .count_documents(doc! {"sandbox_id": claim.sandbox.id.as_str()})
        .await
        .unwrap();
    (rows, log, events)
}

pub(super) async fn startup_ready_proof(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
) -> layer2_core::sandbox::store::AgentStartupReady {
    let effect_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
    };
    assert_ne!(claim.workspace.name, claim.workspace.id.as_str());
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.to_string(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: claim.workspace.resolved_commit.clone().unwrap(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    let provenance = super::super::startup_open::startup_open_provenance(claim).unwrap();
    store
        .agents
        .update_one(
            doc! {"_id": claim.agent.id.as_str()},
            doc! {"$set": {
                "startup_open_payload": record_bson(&payload).unwrap(),
                "startup_open_provenance": record_bson(&provenance).unwrap(),
            }},
        )
        .await
        .unwrap();
    layer2_core::sandbox::store::AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        effect_key: effect_key.to_string(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: claim.workspace.resolved_commit.clone().unwrap(),
    }
}

pub(super) async fn assert_startup_ready_refusals(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::{Superseded, Unresolved};
    let before = startup_pause_rows(store, claim).await;
    let mut changed = proof.clone();
    changed.open_request_sha256 = "c".repeat(64);
    assert_eq!(
        store
            .publish_startup_ready(claim, &changed, at)
            .await
            .unwrap(),
        Superseded
    );
    let row_key = doc! {"_id": claim.agent.id.as_str()};
    let row = store.agents.find_one(row_key.clone()).await.unwrap().unwrap();
    assert!(row.contains_key("startup_open_payload"));
    store
        .agents
        .update_one(
            row_key.clone(),
            doc! {"$set": {"startup_open_payload": mongodb::bson::Bson::Null}},
        )
        .await
        .unwrap();
    let malformed = startup_pause_rows(store, claim).await;
    assert_eq!(
        store.publish_startup_ready(claim, proof, at).await.unwrap(),
        Superseded,
    );
    assert_eq!(startup_pause_rows(store, claim).await, malformed);
    store.agents.replace_one(row_key, row).await.unwrap();
    let mut wrong_sandbox = claim.clone();
    wrong_sandbox.sandbox.id = layer2_core::SandboxId("sbx_wrong".into());
    let mut wrong_workspace = claim.clone();
    wrong_workspace.workspace.id = layer2_core::WorkspaceId("ws_wrong".into());
    let mut stale_tree = claim.clone();
    stale_tree.worktree.revision += 1;
    for altered in [&wrong_sandbox, &wrong_workspace, &stale_tree] {
        assert!(store
            .startup_custody(altered, None)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .publish_startup_ready(altered, proof, at)
                .await
                .unwrap(),
            Superseded
        );
    }
    let mut altered_origin = claim.clone();
    let mut lease = mongodb::bson::serialize_to_document(&claim.lease).unwrap();
    lease.insert("admitted_fence", 2_i64);
    altered_origin.lease = mongodb::bson::deserialize_from_document(lease).unwrap();
    assert!(store
        .startup_custody(&altered_origin, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(startup_pause_rows(store, claim).await, before);

    for (collection, id, changed_parent) in [
        (
            &store.sandboxes,
            claim.sandbox.id.as_str(),
            doc! {"record.lifecycle.home.receipt.storage_reference": "changed-fixture-storage"},
        ),
        (
            &store.workspaces,
            claim.workspace.id.as_str(),
            doc! {"record.name": "changed-directory", "name": "changed-directory"},
        ),
    ] {
        let key = doc! {"_id": id};
        let original = collection.find_one(key.clone()).await.unwrap().unwrap();
        collection
            .update_one(key.clone(), doc! {"$set": changed_parent})
            .await
            .unwrap();
        assert!(store.startup_custody(claim, None).await.unwrap().is_none());
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Superseded
        );
        collection.replace_one(key, original).await.unwrap();
    }
    assert_eq!(startup_pause_rows(store, claim).await, before);

    let key = claim
        .first_command_hold
        .as_ref()
        .expect("budgeted startup fixture");
    let filter = doc! {"_id": key};
    let hold = store
        .model_budget
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    for change in [
        doc! {"record.reservation": {}},
        doc! {"record.agent_id": "agent_wrong"},
    ] {
        store
            .model_budget
            .update_one(filter.clone(), doc! {"$set": change})
            .await
            .unwrap();
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Unresolved
        );
        assert_eq!(startup_pause_rows(store, claim).await, before);
        store
            .model_budget
            .replace_one(filter.clone(), &hold)
            .await
            .unwrap();
    }
    let renewed = store
        .startup_custody(claim, Some(&claim.lease))
        .await
        .unwrap()
        .unwrap();
    assert!(renewed.lease_until_ms >= claim.lease.lease_until_ms);
    assert_eq!(renewed.originating_fence(), claim.lease.originating_fence());
    assert_eq!(
        store.startup_custody(claim, None).await.unwrap(),
        Some(renewed.clone())
    );
    let renewed_again = store
        .startup_custody(claim, Some(&renewed))
        .await
        .unwrap()
        .unwrap();
    assert!(renewed_again.lease_until_ms >= renewed.lease_until_ms);
    assert_eq!(
        store.startup_custody(claim, None).await.unwrap(),
        Some(renewed_again.clone())
    );

    let mut elapsed = claim.clone();
    elapsed.lease.deadline_at_ms = 1;
    let key = doc! {"_id": claim.agent.id.as_str()};
    store
        .agents
        .update_one(
            key.clone(),
            doc! {"$set": {"op_lease.deadline_at_ms": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.startup_custody(&elapsed, None).await,
        Err(super::super::startup_transaction::deadline_error())
    );
    let live = store
        .startup_recovery_custody(&elapsed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(live.deadline_at_ms, 1);
    let mut wrong_owner = elapsed.clone();
    wrong_owner.lease.owner_member = "other-member".into();
    assert!(store
        .startup_recovery_custody(&wrong_owner)
        .await
        .unwrap()
        .is_none());
    let mut stale = elapsed.clone();
    stale.lease.op_fence += 1;
    assert!(store
        .startup_recovery_custody(&stale)
        .await
        .unwrap()
        .is_none());
    let rollback = layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback;
    elapsed.lease.phase = rollback;
    assert!(store
        .startup_recovery_custody(&elapsed)
        .await
        .unwrap()
        .is_none());
    store
        .agents
        .update_one(
            key.clone(),
            doc! {"$set": {"op_lease.phase": record_bson(&rollback).unwrap()}},
        )
        .await
        .unwrap();
    assert!(store
        .startup_custody(&elapsed, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .startup_recovery_custody(&elapsed)
            .await
            .unwrap()
            .unwrap()
            .phase,
        rollback
    );
    store
        .agents
        .update_one(
            key.clone(),
            doc! {"$set": {"op_lease.lease_until_ms": 1_i64}},
        )
        .await
        .unwrap();
    assert!(store
        .startup_recovery_custody(&elapsed)
        .await
        .unwrap()
        .is_none());
    store
        .agents
        .update_one(
            key,
            doc! {"$set": {"op_lease": record_bson(&renewed_again).unwrap()}},
        )
        .await
        .unwrap();
}

pub(super) async fn assert_exact_startup_ready_readback(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::{Replayed, Superseded, Unresolved};
    use mongodb::bson::Bson;

    let agent_filter = doc! {"_id": claim.agent.id.as_str()};
    let agent = store
        .agents
        .find_one(agent_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let receipt = agent.get_document("startup_ready_receipt").unwrap();
    let event: layer2_core::sandbox::SandboxEvent =
        mongodb::bson::deserialize_from_bson(receipt.get("sandbox_event").unwrap().clone())
            .unwrap();
    let event_filter =
        doc! {"_id": crate::store::sandbox_events::event_id(&event.sandbox_id, event.seq)};
    let event_row = store
        .sandbox_events
        .find_one(event_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let command_filter =
        doc! {"_id": claim.first_command.as_ref().unwrap().envelope.command_id.as_str()};
    let command = store
        .agent_commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let original = startup_pause_rows(store, claim).await;
    let publish = || store.publish_startup_ready(claim, proof, at);
    let different_time = "2026-01-01T00:00:00Z";

    for (change, expected) in [
        (
            doc! {"startup_ready_receipt": Bson::Array(vec![Bson::Document(receipt.clone())])},
            Unresolved,
        ),
        (
            doc! {"startup_ready_receipt.receiver_epoch": 99_i64},
            Superseded,
        ),
        (
            doc! {"startup_ready_receipt.open_provenance": {}},
            Unresolved,
        ),
        (doc! {"startup_ready_receipt.worktree": {}}, Unresolved),
        (doc! {"startup_ready_receipt.logs": Bson::Null}, Unresolved),
        (
            doc! {"startup_ready_receipt.source_log_head": Bson::Int32(1)},
            Unresolved,
        ),
        (
            doc! {"startup_ready_receipt.sandbox_event.appended_at": different_time},
            Unresolved,
        ),
        (
            doc! {"startup_ready_receipt.logs.1.appended_at": different_time},
            Unresolved,
        ),
    ] {
        store
            .agents
            .update_one(agent_filter.clone(), doc! {"$set": &change})
            .await
            .unwrap();
        let changed = startup_pause_rows(store, claim).await;
        assert_ne!(changed, original, "fixture changed no field: {change:?}");
        assert_eq!(publish().await.unwrap(), expected, "{change:?}");
        assert_eq!(
            startup_pause_rows(store, claim).await,
            changed,
            "{change:?}"
        );
        assert_eq!(
            store
                .agent_commands
                .find_one(command_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&command)
        );
        store
            .agents
            .replace_one(agent_filter.clone(), &agent)
            .await
            .unwrap();
    }

    for (collection, id, change) in [
        (
            &store.sandboxes,
            claim.sandbox.id.as_str(),
            doc! {"record.lifecycle.home.receipt.storage_reference": "changed-ready-storage"},
        ),
        (
            &store.workspaces,
            claim.workspace.id.as_str(),
            doc! {"record.name": "changed-ready-directory", "name": "changed-ready-directory"},
        ),
    ] {
        let filter = doc! {"_id": id};
        let parent = collection.find_one(filter.clone()).await.unwrap().unwrap();
        collection
            .update_one(filter.clone(), doc! {"$set": &change})
            .await
            .unwrap();
        let changed = startup_pause_rows(store, claim).await;
        assert_ne!(changed, original, "fixture changed no parent: {change:?}");
        assert_eq!(publish().await.unwrap(), Unresolved, "{change:?}");
        assert_eq!(startup_pause_rows(store, claim).await, changed);
        collection.replace_one(filter, parent).await.unwrap();
        assert_eq!(publish().await.unwrap(), Replayed);
    }

    store
        .sandbox_events
        .update_one(
            event_filter.clone(),
            doc! {"$set": {"record.appended_at": different_time}},
        )
        .await
        .unwrap();
    let changed_event = store
        .sandbox_events
        .find_one(event_filter.clone())
        .await
        .unwrap();
    assert_ne!(changed_event.as_ref(), Some(&event_row));
    assert_eq!(publish().await.unwrap(), Unresolved);
    assert_eq!(
        store
            .sandbox_events
            .find_one(event_filter.clone())
            .await
            .unwrap(),
        changed_event
    );
    store
        .sandbox_events
        .replace_one(event_filter.clone(), &event_row)
        .await
        .unwrap();

    assert_eq!(publish().await.unwrap(), Replayed);
    assert_eq!(startup_pause_rows(store, claim).await, original);
    assert_eq!(
        store
            .sandbox_events
            .find_one(event_filter)
            .await
            .unwrap()
            .as_ref(),
        Some(&event_row)
    );
    assert_eq!(
        store
            .agent_commands
            .find_one(command_filter)
            .await
            .unwrap()
            .as_ref(),
        Some(&command)
    );
}

pub(super) async fn assert_malformed_startup_release(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::Unresolved;
    let id = &claim.first_command.as_ref().unwrap().envelope.command_id;
    let filter = doc! {"_id": id.as_str()};
    let original = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    for change in [
        doc! {"startup_release_fence": 1_i32},
        doc! {"startup_operation.extra": true},
        doc! {"status": "pending_startup", "record.status": "pending_startup"},
    ] {
        let before = startup_pause_rows(store, claim).await;
        store
            .agent_commands
            .update_one(filter.clone(), doc! {"$set": change})
            .await
            .unwrap();
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Unresolved
        );
        assert_eq!(startup_pause_rows(store, claim).await, before);
        store
            .agent_commands
            .replace_one(filter.clone(), &original)
            .await
            .unwrap();
    }
}
