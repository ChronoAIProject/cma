use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::outbox::home::{tests::settle_claimed_home, HomeReleaseFailure};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::{
    sealed_retirement_worker, NativeRetirementObservation, RecordingRetirementProvider,
};
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, DebtCandidate, DebtPayload, WriteDisposition,
};
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD, restart_cancel::TEARDOWN, restart_dispatch::DISPATCH_FIELD,
        restart_teardown::FINISHED,
    },
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentRestartDispatch};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};
use mongodb::bson::DateTime;

pub(super) async fn exercise_restart_seal(
    segmented: bool,
    original_present: bool,
    missing_binding: bool,
) {
    let (client, name) = database("retire_restart_seal").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (mut stopped, mut source) = stopped_agent(&store).await;
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let mut parent = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let provider = prepare_native_parent(&store, &mut parent, &mut source).await;
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();

    let now = SystemTime::now();
    let (request, accepted, dispatch) = arm_restart(&store, &stopped, &source, &parent, now).await;
    if missing_binding {
        let previous = parent.revision;
        parent.runtime = None;
        parent.revision += 1;
        store.save_sandbox(previous, parent.clone()).await.unwrap();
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

    settle_confirmed_home(
        &peer,
        &provider,
        debt,
        &target,
        &sealed_parent,
        original_present,
    )
    .await;
    let retired = finish_sealed_retirement(&peer, &parent.id).await;
    assert!(retired.lifecycle.home.unwrap().released);
    assert_eq!(peer.get_agent(&stopped.id).await.unwrap(), Some(terminal));
    assert_eq!(peer.agent_log(&stopped.id, 0, 50).await.unwrap(), log);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn prepare_native_parent(
    store: &MongoSandboxStore,
    parent: &mut Sandbox,
    source: &mut AgentRestartSource,
) -> RecordingRetirementProvider {
    let key_sha256 = "b".repeat(64);
    let current = parent.credential.current.as_mut().unwrap();
    current.provider_key_id = format!("provided-{key_sha256}");
    current.expires_at.clear();
    parent.credential.source =
        layer2_core::sandbox::SandboxCredentialSource::Provided { key_sha256 };
    let provider = RecordingRetirementProvider::new(parent).await;
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let binding = parent.runtime.as_ref().unwrap();
    let previous = parent.revision;
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    source.runtime.runtime.home_identity = home.identity().unwrap();
    source.runtime.boot_id = binding.boot_id.clone().unwrap();
    let result = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "revision": i64::try_from(previous).unwrap()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    provider
}

pub(super) async fn finish_sealed_retirement(
    store: &Arc<MongoSandboxStore>,
    id: &SandboxId,
) -> Sandbox {
    let routing = DispatchRouting::fixture();
    let worker = sealed_retirement_worker(store.clone()).await;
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
    provider: &RecordingRetirementProvider,
    home: &DebtCandidate,
    target: &RetireTarget<'_>,
    sealed: &Sandbox,
    original_present: bool,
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
    let release = provider.home_release(home);
    for (observation, refusal) in [
        (
            NativeRetirementObservation::OriginalTerminating,
            HomeReleaseFailure::Retry(AttemptError::Unavailable),
        ),
        (
            NativeRetirementObservation::Replacement,
            HomeReleaseFailure::Permanent(AttemptError::AuthorityMismatch),
        ),
    ] {
        provider.set_observation(observation);
        assert_eq!(
            settle_claimed_home(&release, home, &claim, &|| true).await,
            Err(refusal)
        );
        assert_eq!(
            store
                .publish_retirement(target, now, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(
            store.get_sandbox(&sealed.id).await.unwrap().as_ref(),
            Some(sealed)
        );
    }
    provider.set_observation(if original_present {
        NativeRetirementObservation::OriginalPresent
    } else {
        NativeRetirementObservation::OriginalAbsent
    });
    let result = settle_claimed_home(&release, home, &claim, &|| true)
        .await
        .unwrap();
    let AttemptResult::Settled { evidence_id } = &result else {
        panic!("the exact confirmed home requires a settlement receipt");
    };
    assert!(!evidence_id.is_empty());
    assert_eq!(
        outbox.finish_claim(&claim, result, now).await.unwrap(),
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
    let request = request(stopped, source, "retire-fix-forward", [1; 32]);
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
    let mut open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, parent, &tree),
        Some(source.conversation_id.clone()),
    );
    open.restart_runtime = Some(source.runtime.clone());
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

pub(super) async fn seed_dispatched_teardown(
    store: &MongoSandboxStore,
    stopped: &Agent,
    source: &AgentRestartSource,
    now: SystemTime,
) -> (
    Sandbox,
    Agent,
    AgentRestartRequest,
    AgentRestartAcceptance,
    AgentRestartDispatch,
) {
    let mut retiring = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (restart, accepted, dispatch) = arm_restart(store, stopped, source, &retiring, now).await;
    let armed = &dispatch.claimed;
    let revision = retiring.revision;
    retiring.begin_retirement(rfc3339_at(now)).unwrap();
    store
        .save_sandbox(revision, retiring.clone())
        .await
        .unwrap();
    let scheduled = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(armed),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(
        (scheduled.status, scheduled.work.step),
        (AgentStatus::Starting, AgentWorkStep::RestartTeardown)
    );
    (retiring, scheduled, restart, accepted, dispatch)
}

pub(super) async fn assert_sidecars_present(store: &MongoSandboxStore, id: &AgentId) {
    let row = store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(FINISHED));
    for key in [
        ACTIVE_RESTART_FIELD,
        DISPATCH_FIELD,
        TEARDOWN,
        RESTART_PREDECESSOR_FIELD,
    ] {
        assert!(row.contains_key(key), "sidecar {key} must remain intact");
    }
}
