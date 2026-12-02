use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, DebtCandidate, DebtPayload, WriteDisposition,
};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentRestartDispatch};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};
use mongodb::bson::DateTime;

pub(super) async fn exercise_restart_seal(
    segmented: bool,
    missing_binding: bool,
    from_paused: bool,
) {
    let (client, name) = database("retire_restart_seal").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source, parent) = native_restart_fixture(&client, &name, &store, segmented).await;
    let mut parent = parent;
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();

    let now = SystemTime::now();
    let (request, accepted, dispatch) = arm_restart(&store, &stopped, &source, &parent, now).await;
    if missing_binding || from_paused {
        let previous = parent.revision;
        let retained = parent.runtime.take().unwrap();
        if from_paused {
            parent.status = SandboxStatus::Paused;
            parent.lifecycle.suspended_runtime = Some(Box::new(retained));
            parent.lifecycle.home_recovery =
                Some(Box::new(layer2_core::sandbox::SandboxHomeRecovery {
                    home_identity: home.identity().unwrap(),
                    source_generation: 1,
                    resume_pause: None,
                }));
        }
        parent.revision += 1;
        let installed = store.sandboxes.update_one(
            doc! {"_id": parent.id.as_str(), "revision": i64::try_from(previous).unwrap()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        ).await.unwrap();
        assert_eq!(installed.modified_count, 1);
        assert_eq!(
            store.get_agent(&stopped.id).await.unwrap(),
            Some(dispatch.claimed.clone())
        );
    }
    let history = store.agent_log(&stopped.id, 0, 50).await.unwrap();
    let now_ms = DateTime::now().timestamp_millis();
    let retire = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-with-armed-restart",
        member: "fixture-retiring-manager",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&retire, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("the first retirement must seal the armed restart");
    };

    let peer = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let sealed_parent = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(sealed_parent.status, SandboxStatus::Retiring);
    assert_eq!(sealed_parent.runtime, parent.runtime);
    assert_eq!(
        sealed_parent.lifecycle.suspended_runtime,
        parent.lifecycle.suspended_runtime
    );
    assert_eq!(sealed_parent.lifecycle.home, parent.lifecycle.home);
    let terminal = peer.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert_eq!(terminal.worktree_id, stopped.worktree_id);
    assert_eq!(
        terminal.conversation.conversation_id,
        stopped.conversation.conversation_id
    );
    let log = peer.agent_log(&stopped.id, 0, 50).await.unwrap();
    assert!(log.starts_with(&history));
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );
    assert_eq!(
        peer.prepare_agent_restart_dispatch(dispatch).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        peer.schedule_agent_restart(request).await.unwrap(),
        accepted
    );

    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let due = peer
        .outbox_debts()
        .due_in(&[shard], now_ms, 10)
        .await
        .unwrap();
    let mut homes = due.iter().filter_map(|debt| match &debt.payload {
        DebtPayload::Home(target) => Some((debt, target)),
        _ => None,
    });
    let (debt, exact_home) = homes.next().unwrap();
    assert!(homes.next().is_none());
    assert_eq!(exact_home.home, home.request);
    assert_eq!(
        debt.debt_key,
        layer2_core::DeterministicKeyTree::new(parent.id.as_str(), retire.op_id, receipt.op_fence,)
            .compensation_debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease)
    );

    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        peer.publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        peer.seal_retirement_with_wake(&retire, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    assert_eq!(
        peer.get_sandbox(&parent.id).await.unwrap().as_ref(),
        Some(&sealed_parent)
    );
    assert_eq!(
        peer.get_agent(&stopped.id).await.unwrap().as_ref(),
        Some(&terminal)
    );
    assert_eq!(peer.agent_log(&stopped.id, 0, 50).await.unwrap(), log);

    settle_confirmed_home(&peer, debt, &target).await;
    let retired = finish_sealed_retirement(&peer, &parent.id).await;
    assert_eq!(
        peer.seal_retirement_with_wake(&retire, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after: retired.purge_after.unwrap(),
        }
    );
    assert!(retired.lifecycle.home.unwrap().released);
    assert_eq!(peer.get_agent(&stopped.id).await.unwrap(), Some(terminal));
    assert_eq!(peer.agent_log(&stopped.id, 0, 50).await.unwrap(), log);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn native_restart_fixture(
    client: &Client,
    name: &str,
    store: &MongoSandboxStore,
    segmented: bool,
) -> (Agent, AgentRestartSource, Sandbox) {
    let ready = ready_conversation_fixture(store, "native-restart-retirement").await;
    let mut parent = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let key_sha256 = "b".repeat(64);
    let current = parent.credential.current.as_mut().unwrap();
    current.provider_key_id = format!("provided-{key_sha256}");
    current.expires_at.clear();
    parent.credential.source =
        layer2_core::sandbox::SandboxCredentialSource::Provided { key_sha256 };
    let home = native_home(&parent.id);
    let native = home.native_pool.as_ref().unwrap();
    let generation = native.request.runtime_generation;
    let runtime_id = crate::sandbox::native_retire::original_native_runtime_id(&home).unwrap();
    parent.runtime = Some(RuntimeBinding {
        runtime_id,
        runtime_version: native.request.pool.spec.image.uri.clone(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(generation),
        bound_at: NOW.into(),
    });
    parent.lifecycle.runtime_generation_high_water = generation;
    parent.lifecycle.home = Some(Box::new(home));
    let previous = parent.revision;
    parent.revision += 1;
    let result = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "revision": i64::try_from(previous).unwrap()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let (mut stopped, source) = stop_fixture_on_parent(store, ready, &parent, NOW, MINUTE).await;
    if segmented {
        cancellation::adopt(client, name, store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    (stopped, source, parent)
}

pub(super) async fn finish_sealed_retirement(
    store: &Arc<MongoSandboxStore>,
    id: &SandboxId,
) -> Sandbox {
    let routing = DispatchRouting::fixture();
    let worker = crate::sandbox::restart_retirement_capture_fixture(store.clone(), None).await;
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    let retired = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    retired
}

pub(super) async fn settle_confirmed_home(
    store: &MongoSandboxStore,
    home: &DebtCandidate,
    target: &RetireTarget<'_>,
) {
    let now = DateTime::now().timestamp_millis();
    let outbox = store.outbox_debts();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-restart-home-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original home debt must be claimable");
    };
    assert_eq!(claim.debt_key, home.debt_key);
    assert_eq!(
        store
            .publish_retirement(target, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    // Model the durable outbox publication after provider finality.
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-original-home-finality".into(),
                },
                now,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled)
    );
}

pub(super) async fn arm_restart(
    store: &MongoSandboxStore,
    stopped: &Agent,
    source: &AgentRestartSource,
    parent: &Sandbox,
    now: SystemTime,
) -> (
    AgentRestartRequest,
    AgentRestartAcceptance,
    AgentRestartDispatch,
) {
    let mut request = request(stopped, source, "retire-fix-forward", [1; 32]);
    request.requested_at = rfc3339_at(now);
    let accepted = store.schedule_agent_restart(request.clone()).await.unwrap();
    let claimed = store
        .claim_agent_work(
            &stopped.id,
            "fixture-original-restart",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let work = store.agent_restart_work(&claimed).await.unwrap();
    let tree = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, parent, &tree),
        Some(source.conversation_id.clone()),
    );
    let mut dispatch = AgentRestartDispatch {
        claimed,
        work,
        open,
        dispatched_at: rfc3339_at(now),
    };
    let armed = store
        .prepare_agent_restart_dispatch(dispatch.clone())
        .await
        .unwrap();
    dispatch.work = store.agent_restart_work(&armed).await.unwrap();
    dispatch.claimed = armed;
    (request, accepted, dispatch)
}

pub(super) async fn settle_fixture_stop(
    store: &MongoSandboxStore,
    ready: Agent,
    runtime: &AgentRuntimeLineage,
    requested_at: &str,
    stopped_at: &str,
) -> Agent {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer3_adapter::wire::v4::{
        MutationProvenance, RuntimeIdentity, StopAgentPayload, StopAgentReceipt,
    };
    use layer3_adapter::wire::{FencedReceipt, FencedRequest};
    use layer3_adapter::AgentSlot;

    let admitted = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: requested_at.into(),
        })
        .await
        .unwrap()
        .into_agent();
    let row = store
        .agents
        .find_one(doc! {"_id": admitted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    // Publish the acknowledgement with the canonical executing Stop projection.
    // A retained Agent aggregate still represents in-flight Stop as a work step.
    let prior = row
        .get_document("op_lease")
        .ok()
        .map(|raw| mongodb::bson::deserialize_from_document::<ActiveOpLease>(raw.clone()).unwrap());
    let now_ms = DateTime::now().timestamp_millis();
    let lease = match prior {
        Some(mut lease) => {
            assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
            lease.owner_member = "fixture-agent-owner".into();
            lease.lease_until_ms = now_ms + 60_000;
            lease.deadline_at_ms = now_ms + 60_000;
            lease
        }
        None => ActiveOpLease::successor(
            None,
            "fixture-owner-stop".into(),
            MajorOpKind::StopAgent,
            "fixture-agent-owner".into(),
            now_ms,
        )
        .unwrap(),
    };
    let changed = store
        .agents
        .update_one(
            doc! {"_id": admitted.id.as_str(), "revision": i64::try_from(admitted.revision).unwrap()},
            doc! {"$set": {
                "status": "stopping",
                "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);
    let effect = lease
        .effect_keys(admitted.id.as_str())
        .supervisor_operation_key("stop_agent");
    let slot = AgentSlot::new(admitted.id.as_str());
    let stop = FencedRequest::new_v4(
        lease.op_fence,
        StopAgentPayload {
            rt_op_id: effect.to_string(),
            slot: slot.clone(),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: runtime.sandbox_id.to_string(),
                generation: runtime.generation,
                home_identity: runtime.home_identity.clone(),
                boot_id: runtime.boot_id.clone(),
            },
            workspace_id: Some(admitted.workspace_id.to_string()),
        },
    );
    let acknowledgement = DurableAgentControlReceipt::stop(
        &stop,
        FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: effect.to_string(),
                slot,
                live_processes: 0,
            },
        ),
    )
    .unwrap();
    let mut stopped = admitted.clone();
    stopped.work.settle(stopped_at.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            stopped_at.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    assert!(stopped.operation_lease().is_none());
    assert_eq!(stopped.operation_fence(), lease.op_fence);
    let mut fields = crate::store::agents::agent_replacement_fields(&stopped).unwrap();
    crate::store::agent_log_integrity::carry_integrity_for_revision(
        &row,
        &admitted,
        &stopped,
        &mut fields,
    )
    .unwrap();
    let settlement = doc! {
        "operation_id": &lease.op_id,
        "op_fence": i64::try_from(lease.op_fence).unwrap(),
        "observation_generation": i64::try_from(stopped.revision).unwrap(),
    };
    fields.insert("agent_settled_operation", settlement.clone());
    let finality = mongodb::bson::serialize_to_bson(&acknowledgement).unwrap();
    fields.insert("agent_stop_finality", finality.clone());
    let mut tx = store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        store
            .publish_owner_stop_with_acknowledgement(
                &mut tx,
                &admitted,
                &lease,
                &acknowledgement,
                stopped_at.into(),
                fields
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    assert_eq!(
        store.get_agent(&stopped.id).await.unwrap(),
        Some(stopped.clone())
    );
    let settled = store
        .agents
        .find_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        settled.get_document("agent_settled_operation").unwrap(),
        &settlement
    );
    assert_eq!(settled.get("agent_stop_finality"), Some(&finality));
    stopped
}
