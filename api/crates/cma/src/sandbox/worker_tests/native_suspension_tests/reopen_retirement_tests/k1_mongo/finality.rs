use super::*;

pub(super) async fn fenced_retirement_finality(
    store: &crate::store::MongoSandboxStore,
    native: &fixture::NativeFixture,
    before: &Sandbox,
    retiring: &Sandbox,
) {
    use crate::outbox::home::{tests::settle_claimed_home, HomeReleaseFailure};
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::{CompensationDebtKind, OutboxStatus};

    let lease = retiring.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(retiring.work.lease.is_none());
    let request = |now_ms| RetireRequest {
        sandbox_id: &retiring.id,
        owner: &retiring.owner,
        op_id: &lease.op_id,
        member: "fixture-retirement-peer",
        now_ms,
    };
    let now_ms = store
        .sandbox_phases("retiring")
        .server_time_ms()
        .await
        .unwrap();
    let replayed = store.seal_retirement(&request(now_ms)).await.unwrap();
    let RetirementOutcome::Replayed(receipt) = replayed else {
        panic!("owner DELETE must persist one replayable seal");
    };
    assert_eq!(receipt.op_fence, lease.op_fence);
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, now_ms, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let outbox = store.outbox_debts();
    let buckets = [layer2_core::sandbox_shard_id(retiring.id.as_str())];
    let next_home = |now| {
        let outbox = &outbox;
        async move {
            outbox
                .due_in(&buckets, now, 10)
                .await
                .unwrap()
                .into_iter()
                .find(|debt| debt.kind == CompensationDebtKind::HomeStorageRelease)
                .expect("the exact original Home must remain pending")
        }
    };
    let home_debt = next_home(now_ms).await;
    let DebtPayload::Home(ref recorded) = home_debt.payload else {
        panic!("the confirmed retained Home must be released");
    };
    let original = before.lifecycle.home.as_ref().unwrap();
    assert_eq!(recorded.home, original.request);
    assert_eq!(recorded.receipt, original.receipt);
    let first_delete = {
        let mut state = native.api.state.lock().unwrap();
        let claim = original
            .native_pool
            .as_ref()
            .unwrap()
            .claim
            .as_ref()
            .unwrap();
        let home = original
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_ref()
            .unwrap();
        assert_eq!(state.rows[&native.claim_path]["metadata"]["uid"], claim.uid);
        assert_eq!(state.rows[api::MEMBER]["metadata"]["uid"], home.sandbox_uid);
        assert_eq!(state.rows[api::VOLUME]["metadata"]["uid"], home.pvc_uid);
        assert!(!state.rows.contains_key(api::POD));
        state.lose_member_delete = true;
        let observer = store.clone();
        let original = original.clone();
        let id = before.id.clone();
        state.before_delete = Some(Box::new(move || {
            let observer = observer.clone();
            let original = original.clone();
            let id = id.clone();
            Box::pin(async move {
                let parent = observer.get_sandbox(&id).await.unwrap().unwrap();
                assert_eq!(parent.status, SandboxStatus::Retiring);
                assert_eq!(parent.lifecycle.home.as_ref(), Some(&original));
                assert!(!original.released);
            })
        }));
        state.calls.len()
    };
    let release = retirement_case6::faults::RecordingRetirementProvider::home_release_for(
        native.adapter.clone(),
        &home_debt,
    );
    let ClaimOutcome::Claimed(first) = outbox
        .claim_in(
            &home_debt,
            "fixture-original-cleanup",
            now_ms,
            now_ms + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("first cleanup must acquire the original Home");
    };
    let Err(HomeReleaseFailure::Retry(error)) =
        settle_claimed_home(&release, &home_debt, &first, &|| true).await
    else {
        panic!("the applied delete's lost reply must leave this debt pending");
    };
    let failed_at = outbox.server_time_ms().await.unwrap();
    let retry_at = failed_at + 1;
    assert_eq!(
        outbox
            .finish_claim(
                &first,
                AttemptResult::Retry {
                    next_attempt_at_ms: retry_at,
                    error
                },
                failed_at,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    assert_eq!(
        store
            .publish_retirement(&target, retry_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let held = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert_eq!(held, *retiring);
    assert_eq!(held.lifecycle.home.as_ref(), Some(original));
    assert!(!held.lifecycle.home.unwrap().released);
    {
        let state = native.api.state.lock().unwrap();
        assert!(
            !state.rows.contains_key(&native.claim_path),
            "the original Claim must already be absent after the lost Member DELETE response"
        );
        assert!(!state.rows.contains_key(api::MEMBER));
        assert!(!state.rows.contains_key(api::POD));
        assert!(!state.rows.contains_key(api::VOLUME));
        let deletes: Vec<_> = state.calls[first_delete..]
            .iter()
            .filter_map(|(method, path)| (method == "DELETE").then_some(path.as_str()))
            .collect();
        assert_eq!(
            deletes,
            [native.claim_path.as_str(), api::MEMBER],
            "the Claim DELETE must precede the Member DELETE at the lost-response boundary"
        );
    }
    let retry_at = crate::sandbox::worker_tests::wait_for_outbox_due(&outbox, retry_at).await;
    let candidate = next_home(retry_at).await;
    assert_eq!(candidate.debt_key, home_debt.debt_key);
    assert_eq!(candidate.payload, home_debt.payload);
    let ClaimOutcome::Claimed(replacement) = outbox
        .claim_in(
            &candidate,
            "fixture-successor-cleanup",
            retry_at,
            retry_at + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("the successor must acquire the same durable outbox debt");
    };
    let result = settle_claimed_home(&release, &candidate, &replacement, &|| true)
        .await
        .unwrap();
    assert_eq!(
        outbox
            .finish_claim(&replacement, result, retry_at)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    {
        let state = native.api.state.lock().unwrap();
        let deletes: Vec<_> = state.calls[first_delete..]
            .iter()
            .filter_map(|(method, path)| (method == "DELETE").then_some(path.as_str()))
            .collect();
        assert_eq!(deletes, [native.claim_path.as_str(), api::MEMBER]);
        for path in [
            native.claim_path.as_str(),
            api::MEMBER,
            api::POD,
            api::VOLUME,
        ] {
            assert!(!state.rows.contains_key(path));
        }
    }
    let RetirementPublication::Retired { purge_after } = store
        .publish_retirement(&target, retry_at, retention)
        .await
        .unwrap()
    else {
        panic!("only exact original Home finality may close retirement");
    };
    let done = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert_eq!(done.status, SandboxStatus::Retired);
    assert!(done.runtime.is_none() && done.lifecycle.suspended_runtime.is_none());
    assert_eq!(done.id, before.id);
    assert_eq!(done.owner, before.owner);
    let released = done.lifecycle.home.as_ref().unwrap();
    assert!(released.released);
    assert_eq!(released.request, original.request);
    assert_eq!(released.receipt, original.receipt);
    assert!(done.work.lease.is_none());
    let pool = released.native_pool.as_ref().unwrap();
    let original_pool = original.native_pool.as_ref().unwrap();
    assert!(pool.cleaned);
    assert_eq!(pool.request, original_pool.request);
    assert_eq!(pool.claim, original_pool.claim);
    assert_eq!(
        store.seal_retirement(&request(retry_at)).await.unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
}
