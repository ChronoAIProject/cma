use super::super::super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_after_lost_resume_response_deletes_the_same_crd_without_adopting_a_new_process()
{
    use super::super::super::retirement_case6::faults::RecordingRetirementProvider;
    use super::super::super::status_reuse_tests::ReviveRuntime;
    use crate::outbox::home::tests::settle_claimed_home;
    use crate::sandbox::native_retire::{
        original_native_runtime_id, RetireRequest, RetireTarget, RetirementOutcome,
        RetirementPublication,
    };
    use crate::sandbox::worker::lifecycle::support::RetainedEffectError;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::SandboxHomeRecovery;
    use layer2_core::OutboxStatus;
    use layer3_adapter::AdapterError;

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let mut paused = MongoSandboxStore::retained_pause_fixture_sandbox();
    let provider = RecordingRetirementProvider::new(&mut paused).await;
    let provider_start = provider.trace_position();
    paused.credential.current = None;
    paused.credential.delivered = false;
    let original_home = paused.lifecycle.home.clone();
    let attachment = original_home.as_ref().unwrap().attachment().unwrap();
    let original = paused.runtime.take().unwrap();
    paused.lifecycle.suspended_runtime = Some(Box::new(original.clone()));
    paused.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: attachment.identity().unwrap(),
        source_generation: original.provision_generation.unwrap(),
        resume_pause: None,
    }));
    paused.status = SandboxStatus::Paused;
    store.create_sandbox(paused.clone()).await.unwrap();

    let at = layer2_core::now_rfc3339();
    let reviving = store
        .admit_provided_credential_revive_fixture(&paused, &at)
        .await;
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let ctx = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(ctx.lease.phase, OpExecPhase::Executing);
    assert_eq!(
        ctx.runtime_generation,
        original.provision_generation.unwrap() + 1
    );
    let runtime = Arc::new(ReviveRuntime::new(&reviving, ctx.runtime_generation));
    runtime.lose_resume.store(true, Ordering::SeqCst);
    let worker = retained_worker(store.clone(), runtime.clone()).await;
    assert!(matches!(
        worker
            .resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &original.runtime_version,
                ctx.runtime_generation,
                None,
            )
            .await,
        Err(RetainedEffectError::Adapter(AdapterError::Unavailable(_)))
    ));
    assert!(runtime.resumed.load(Ordering::SeqCst));
    let pending = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(pending.status, SandboxStatus::Reviving);
    assert_eq!(pending.in_flight_operation(), Some(&ctx.lease));
    assert!(pending.runtime.is_none());
    assert_eq!(pending.lifecycle.home, original_home);
    assert_eq!(pending.retained_runtime_binding(), Some(&original));

    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &paused.id,
            owner: &paused.owner,
            op_id: "fixture-retire-after-lost-resume",
            member: &ctx.lease.owner_member,
            now_ms: now,
        })
        .await
        .unwrap()
    else {
        panic!("retirement must preempt the admitted Revive");
    };
    assert_eq!(receipt.op_fence, ctx.lease.op_fence + 1);
    let retiring = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert!(retiring.runtime.is_none());
    assert_eq!(retiring.lifecycle.home, original_home);

    let outbox = store.outbox_debts();
    let due = outbox.due_in(&[shard], now, 2).await.unwrap();
    let [home] = due.as_slice() else {
        panic!("expected one exact native Home debt");
    };
    let DebtPayload::Home(target) = &home.payload else {
        panic!("the original confirmed Home must own retirement cleanup");
    };
    assert_eq!(target.home, attachment.request);
    assert_eq!(target.receipt.as_ref(), Some(&attachment.receipt));
    assert_eq!(
        original_native_runtime_id(original_home.as_deref().unwrap()).unwrap(),
        original.runtime_id
    );

    let publication = RetireTarget {
        sandbox_id: &paused.id,
        owner: &paused.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        store
            .publish_retirement(&publication, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let release = provider.home_release(home);
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-home-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the exact native Home debt must be claimable");
    };
    let result = settle_claimed_home(&release, home, &claim, &|| true)
        .await
        .unwrap();
    assert_eq!(
        outbox.finish_claim(&claim, result, now).await.unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(matches!(
        store
            .publish_retirement(&publication, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    provider.assert_original_deleted(provider_start);
    let retired = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.lifecycle.home.unwrap().released);
    assert!(retired.runtime.is_none());
    database.drop().await.unwrap();
}
