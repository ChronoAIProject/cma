use super::*;
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use std::time::{Duration, SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retry_policy_mongo_agent_due_time_survives_reopen_and_lease_takeover() {
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::agent_ownership::{
        Authority, OwnershipToken, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use std::collections::BTreeSet;

    let (client, name) = database("retry_policy_agent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = ready_conversation_fixture(&store, "retry_policy").await;
    let admitted = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let current = admitted.agent();
    assert_eq!(current.status, AgentStatus::Stopping);
    let mut authority = Authority::new(
        OwnershipToken {
            agent_id: current.id.clone(),
            instance_id: "worker".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(120),
    );
    let candidate = ScopedCandidate {
        id: current.id.clone(),
        sandbox_id: current.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(current.sandbox_id.as_str()),
        placement_revision: 1,
    };
    let buckets = [candidate.shard_id];
    let initial_scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let (mut current, _, _, _, mut lease, _, _) = authority
        .run(store.claim_scoped_agent_control(&initial_scope, &candidate, SystemTime::now()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    let origin = lease.originating_fence();
    let history = store.agent_log(&current.id, 0, 20).await.unwrap();
    let mut member = "worker";
    let mut store = store;
    for attempt in 0..14_u32 {
        assert_eq!(current.work.attempts, attempt);
        let base = Duration::from_secs(30);
        let decision = work_retry_policy(
            WorkRetryClass::Maintenance,
            WorkRetryFailure::Transient,
            attempt,
            base,
        );
        assert_eq!(
            authority
                .run(store.retry_scoped_agent_control(
                    &current,
                    &lease,
                    history.last(),
                    "agent_runtime_unavailable",
                    if decision.parked {
                        decision.delay
                    } else {
                        base
                    },
                ))
                .await
                .unwrap()
                .unwrap(),
            TransitionOutcome::Applied
        );
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        let saved = reopened.get_agent(&current.id).await.unwrap().unwrap();
        assert_eq!(saved.revision, current.revision + 1);
        assert_eq!(saved.work.attempts, attempt + 1);
        assert_eq!(saved.conversation, current.conversation);
        assert_eq!(
            reopened.agent_log(&current.id, 0, 20).await.unwrap(),
            history
        );
        let updated = layer2_core::seconds_from_rfc3339(&saved.updated_at).unwrap();
        let due_seconds = layer2_core::seconds_from_rfc3339(&saved.work.ready_at).unwrap();
        assert_eq!(due_seconds - updated, decision.delay.as_secs());
        assert_eq!(decision.parked, attempt >= 12);
        let due = SystemTime::UNIX_EPOCH + Duration::from_secs(due_seconds);
        let scope = WorkScope {
            member_instance_id: member,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        assert!(reopened
            .due_scoped_agent_controls(&scope, due - Duration::from_secs(1), 10, &BTreeSet::new())
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            reopened
                .due_scoped_agent_controls(&scope, due, 10, &BTreeSet::new())
                .await
                .unwrap(),
            vec![candidate.clone()]
        );
        let (next, _, _, _, renewed, _, _) = authority
            .run(reopened.claim_scoped_agent_control(&scope, &candidate, due))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(next.work.attempts, attempt + 1);
        assert_eq!(renewed.op_id, lease.op_id);
        assert_eq!(renewed.originating_fence(), origin);
        current = next;
        lease = renewed;
        if attempt == 12 {
            // Expire only this fixture's exact operation lease on Mongo's clock.
            let matched = reopened.agents.update_one(
                doc! {"_id": current.id.as_str(), "op_lease": mongodb::bson::serialize_to_bson(&lease).unwrap()},
                doc! {"$set": {"op_lease.lease_until_ms": 0_i64}},
            ).await.unwrap();
            assert_eq!(matched.matched_count, 1);
            member = "replacement";
            authority = Authority::new(
                OwnershipToken {
                    agent_id: current.id.clone(),
                    instance_id: member.into(),
                    epoch: 2,
                    protocol: PROTOCOL_VERSION,
                },
                tokio::time::Instant::now() + Duration::from_secs(120),
            );
            let replacement = WorkScope {
                member_instance_id: member,
                ..scope
            };
            let (next, _, _, _, takeover, _, _) = authority
                .run(reopened.claim_scoped_agent_control(&replacement, &candidate, due))
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert!(takeover.op_fence > lease.op_fence);
            assert_eq!(takeover.op_id, lease.op_id);
            assert_eq!(takeover.originating_fence(), origin);
            assert_eq!(next.work.attempts, current.work.attempts);
            current = next;
            lease = takeover;
        }
        store = reopened;
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retry_policy_mongo_retirement_debt_remains_discoverable_at_its_due_time() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
    use layer2_core::{CompensationDebtKind, OutboxStatus};

    let (client, name) = database("retry_policy_sandbox").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut initial = sandbox("sbx_retry_policy");
    initial.credential.current = None;
    initial.credential.delivered = false;
    initial.lifecycle.home = Some(Box::new(native_home(&initial.id)));
    initial.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(initial.clone()).await.unwrap();
    let hello = client
        .database("admin")
        .run_command(doc! {"hello": 1})
        .await
        .unwrap();
    let mongo_now = hello.get_datetime("localTime").unwrap().timestamp_millis();
    // Drive retries on a historical timeline while authorizing writes against
    // the real MongoDB clock.
    let mut now_ms = mongo_now - 86_400_000;
    let request = RetireRequest {
        sandbox_id: &initial.id,
        owner: &initial.owner,
        op_id: "fixture-retire-retry",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("the original home must be sealed for retirement");
    };
    let sealed = store.get_sandbox(&initial.id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(initial.id.as_str());
    let outbox = store.outbox_debts();
    for attempt in 0..5 {
        let candidates = outbox.due_in(&[shard], now_ms, 10).await.unwrap();
        let [current] = candidates.as_slice() else {
            panic!("the exact retirement debt must be due");
        };
        assert_eq!(current.kind, CompensationDebtKind::HomeStorageRelease);
        assert_eq!(current.origin_fence, Some(receipt.op_fence));
        assert_eq!(current.attempts, u64::from(attempt));
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(current, "fixture-worker", now_ms, mongo_now + 120_000)
            .await
            .unwrap()
        else {
            panic!("the due retirement debt must be claimable");
        };
        let decision = work_retry_policy(
            WorkRetryClass::Maintenance,
            WorkRetryFailure::ExternalAction,
            attempt,
            Duration::from_secs(30),
        );
        let due_ms = now_ms + i64::try_from(decision.delay.as_millis()).unwrap();
        let retry = AttemptResult::Retry {
            next_attempt_at_ms: due_ms,
            error: AttemptError::Unavailable,
        };
        assert_eq!(
            outbox
                .finish_claim(&claim, retry.clone(), now_ms)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        let peer = reopened.outbox_debts();
        assert_eq!(
            reopened.get_sandbox(&initial.id).await.unwrap(),
            Some(sealed.clone())
        );
        assert!(peer
            .due_in(&[shard], due_ms - 1, 10)
            .await
            .unwrap()
            .is_empty());
        let due = peer.due_in(&[shard], due_ms, 10).await.unwrap();
        let [next] = due.as_slice() else {
            panic!("the retained retry must be discoverable at its due time");
        };
        assert_eq!(next.debt_key, current.debt_key);
        assert_eq!(next.attempts, current.attempts + 1);
        assert_eq!(next.payload, current.payload);
        assert_eq!(
            peer.finish_claim(&claim, retry, now_ms).await.unwrap(),
            WriteDisposition::Superseded
        );
        assert_eq!(decision.parked, attempt >= 3);
        now_ms = due_ms;
    }
    client.database(&name).drop().await.unwrap();
}
