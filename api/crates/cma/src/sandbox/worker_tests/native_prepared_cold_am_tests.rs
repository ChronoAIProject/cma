//! Cold-AM Ready verification across preparation lease takeover (MongoDB + K8s + real layer4-runtime).
#[path = "native_prepared_cold_am_tests/cache_isolation_tests.rs"]
mod cache_isolation_tests;
#[path = "native_prepared_cold_am_tests/cutover_tests.rs"]
mod cutover_tests;
#[path = "native_prepared_cold_am_tests/ended_target_tests.rs"]
mod ended_target_tests;
#[path = "native_prepared_cold_am_tests/fixture.rs"]
mod fixture;
#[path = "native_prepared_cold_am_tests/k8s_api.rs"]
mod k8s_api;
#[path = "native_prepared_cold_am_tests/runtime_process.rs"]
mod runtime_process;
#[path = "native_prepared_cold_am_tests/transport.rs"]
mod transport;
#[path = "native_prepared_cold_am_tests/v2_ready_tests.rs"]
mod v2_ready_tests;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::wire::{ResponseFrame, WireOperation};
use layer3_adapter::{AdapterError, AgentSlot, ConversationId};
use mongodb::bson::Document;

use fixture::{payload_from_doc, AmInstance, ColdAmEnv};
use k8s_api::{MEMBER, POD, PODS};

fn expected_open_op(sandbox_id: &str, op_id: &str, orig_fence: u64) -> String {
    DeterministicKeyTree::new(sandbox_id, op_id, orig_fence)
        .supervisor_operation_key("open_agent_complete")
        .to_string()
}

fn assert_zero_side_effects(env: &ColdAmEnv, am: &AmInstance, open_baseline: usize) {
    let t = &am.proxy.telemetry;
    assert_eq!(
        t.owner_headers.load(Ordering::SeqCst),
        0,
        "zero owner headers"
    );
    assert_eq!(
        t.owner_claims.load(Ordering::SeqCst),
        0,
        "zero owner claims"
    );
    assert_eq!(
        t.ws_upgrades.load(Ordering::SeqCst),
        0,
        "zero WebSocket upgrades"
    );
    assert_eq!(
        t.output_ack_or_drain_calls.load(Ordering::SeqCst),
        0,
        "zero output ack or drain calls"
    );
    assert_eq!(
        am.adapter.reconnect_calls.load(Ordering::SeqCst),
        0,
        "zero reconnect_agent calls"
    );
    assert_eq!(
        t.open_mutations.load(Ordering::SeqCst),
        open_baseline,
        "zero extra Open mutations"
    );
    assert_eq!(t.retire_calls.load(Ordering::SeqCst), 0, "zero retirements");
    assert_eq!(
        env.api.state.lock().unwrap().deletes.load(Ordering::SeqCst),
        0,
        "zero native K8s deletes or Home releases"
    );
}

fn assert_same_active_claim(at_claim: &Document, at_validated: &Document) {
    for field in [
        "_id",
        "state",
        "revision",
        "lease_token",
        "record",
        "workspace_completion_v1",
    ] {
        assert_eq!(
            at_validated.get(field),
            at_claim.get(field),
            "post-renewal active claim field `{field}` must match B's claim snapshot"
        );
    }
}

fn assert_preserved_ready_baseline(
    baseline: &Document,
    final_doc: &Document,
    expected_rev: i64,
    expected_fence: u64,
) {
    assert_eq!(final_doc.get_str("state").unwrap(), "ready");
    assert_eq!(final_doc.get_i64("revision").unwrap(), expected_rev);
    assert_eq!(
        final_doc
            .get_document("lease_token")
            .unwrap()
            .get_i64("fence")
            .unwrap(),
        expected_fence as i64
    );
    assert_eq!(
        final_doc.get("workspace_completion_v1"),
        baseline.get("workspace_completion_v1"),
        "preserved workspace completion proof must match Ready baseline"
    );
    let base_payload = payload_from_doc(baseline);
    let final_payload = payload_from_doc(final_doc);
    assert_eq!(final_payload.id, base_payload.id);
    assert_eq!(final_payload.runtime, base_payload.runtime);
    assert_eq!(final_payload.home, base_payload.home);
    assert_eq!(
        final_payload.installed_request_sha256,
        base_payload.installed_request_sha256
    );
    assert_eq!(final_payload.workspaces, base_payload.workspaces);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
fn native_prepared_ready_cold_am_fences_status_during_lease_takeover() {
    std::thread::Builder::new()
        .name("prepared-ready-cold-am".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    positive_uncontended_cold_am_handoff().await;
                    request_leg_lease_takeover_rejects_stale_fence().await;
                    response_leg_lease_takeover_blocks_delayed_ok().await;
                });
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

fn positive_uncontended_cold_am_handoff() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str();
        let ready_rev = ready_doc.get_i64("revision").unwrap();
        let ready_check_after = ready_doc.get_str("check_after").unwrap().to_owned();
        let runtime = ready_record.runtime.as_ref().unwrap();
        let home_identity = ready_record
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let workspace_id = ready_record.workspaces[0].id.to_string();
        let slot = AgentSlot::new(ready_record.workspaces[0].agents[0].id.as_str());
        let conversation = ConversationId::new(
            ready_record.workspaces[0].agents[0]
                .conversation_id
                .as_deref()
                .unwrap(),
        );
        assert_eq!(open_receipt.conversation_id, conversation);
        assert_eq!(
            env.am_a
                .proxy
                .telemetry
                .open_mutations
                .load(Ordering::SeqCst),
            1
        );

        // Cold AM B starts with completely empty runtime, assignment, and attachment caches.
        let assignments_before = env.api.state.lock().unwrap().assignments.len();
        env.make_due(sandbox_id).await;
        let due_check_after = env
            .majority_doc(sandbox_id)
            .await
            .get_str("check_after")
            .unwrap()
            .to_owned();
        let claim_b = env.claim_ready(&env.am_b, sandbox_id).await;
        let fence_b = claim_b.claim_fence();
        let expected_op = expected_open_op(
            sandbox_id,
            claim_b.operation_id(),
            claim_b.originating_fence(),
        );
        assert_eq!(open_receipt.rt_op_id, expected_op);

        Box::pin(env.am_b.worker.run_claim(&env.am_b.store, claim_b))
            .await
            .unwrap();

        // Cold AM B obtained a fresh acknowledged Pod assignment & executed post-exchange Pod/policy
        // reads strictly AFTER the supervisor returned the PreparedAgentStatus reply.
        let cursors = env
            .am_b
            .proxy
            .telemetry
            .status_response_k8s_cursors
            .lock()
            .unwrap()
            .clone();
        assert_eq!(cursors.len(), 1);
        let (assignments_after, post_calls) = {
            let st = env.api.state.lock().unwrap();
            (st.assignments.len(), st.calls[cursors[0]..].to_vec())
        };
        assert_eq!(
            assignments_after,
            assignments_before + 1,
            "cold AM B must adopt via /exec"
        );
        assert!(
            post_calls.iter().any(|(m, p)| m == "GET" && p == MEMBER)
                && post_calls
                    .iter()
                    .any(|(m, p)| m == "GET" && (p == POD || p == PODS)),
            "native post-exchange Sandbox policy and Pod checks must run AFTER PreparedAgentStatus response; saw {post_calls:?}"
        );

        // Exactly one PreparedAgentStatus exchange matching exact durable identity, fence & Open key.
        let reqs = env
            .am_b
            .proxy
            .telemetry
            .status_requests
            .lock()
            .unwrap()
            .clone();
        let resps = env
            .am_b
            .proxy
            .telemetry
            .status_responses
            .lock()
            .unwrap()
            .clone();
        assert_eq!(reqs.len(), 1);
        assert_eq!(resps.len(), 1);
        assert_eq!(reqs[0].sandbox_id, sandbox_id);
        assert_eq!(reqs[0].generation, 1);
        assert_eq!(reqs[0].home_identity, home_identity);
        assert_eq!(reqs[0].boot_id, runtime.boot_id.as_deref().unwrap());
        assert_eq!(reqs[0].workspace_id, workspace_id);
        assert_eq!(reqs[0].slot, slot);
        assert_eq!(reqs[0].open_rt_op_id, expected_op);
        assert_eq!(reqs[0].conversation_id, conversation);
        assert_eq!(reqs[0].authority_fence, fence_b);
        let ResponseFrame::PreparedAgentStatus(status_reply) = &resps[0] else {
            panic!(
                "expected PreparedAgentStatus reply on cold AM B, got {:?}",
                resps[0]
            );
        };
        status_reply.validate_for(&reqs[0]).unwrap();

        // Majority read shows Ready -> Ready, single revision increment, preserved proofs & next check.
        let after_doc = env.majority_doc(sandbox_id).await;
        assert_preserved_ready_baseline(&ready_doc, &after_doc, ready_rev + 1, fence_b);
        let next_check_after = after_doc.get_str("check_after").unwrap();
        assert!(
            next_check_after > due_check_after.as_str()
                && next_check_after >= ready_check_after.as_str(),
            "Ready publication must reschedule check_after into the future (due={due_check_after}, baseline={ready_check_after}, next={next_check_after})"
        );
        assert_zero_side_effects(&env, &env.am_b, 0);
        eprintln!(
            "positive_uncontended_cold_am_handoff sandbox_id={sandbox_id} fence_b={fence_b} rev={}->{} post_k8s_calls={}",
            ready_rev,
            ready_rev + 1,
            post_calls.len()
        );
        env.cleanup().await;
    })
}

fn request_leg_lease_takeover_rejects_stale_fence() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str().to_owned();
        let ready_rev = ready_doc.get_i64("revision").unwrap();

        // Arm request-leg barrier on AM A's PreparedAgentStatus before layer4-runtime evaluates it.
        let (a_reached, a_release) = env.am_a.proxy.arm_before_status();
        env.make_due(&sandbox_id).await;
        let claim_a = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_a = claim_a.claim_fence();
        let orig_op = claim_a.operation_id().to_owned();
        let orig_fence = claim_a.originating_fence();
        let a_claimed_doc = env.majority_doc(&sandbox_id).await;
        let a_token: Document = a_claimed_doc.get_document("lease_token").unwrap().clone();

        let mut a_future = Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_a));

        // Wait for AM A to complete initial renewal and reach the request-leg status barrier.
        tokio::select! {
            res = &mut a_future => panic!("AM A finished before reaching request barrier: {res:?}"),
            _ = a_reached => {}
        }
        let intercepted = env
            .am_a
            .proxy
            .telemetry
            .status_requests
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert_eq!(intercepted.authority_fence, fence_a);
        assert_eq!(intercepted.open_rt_op_id, open_receipt.rt_op_id);

        // Conditionally expire ONLY A's lease_until matching (_id, revision, A's lease_token).
        env.expire_claim_lease(&sandbox_id, ready_rev, &a_token)
            .await;

        // Cold AM B claims at fB = fA + 1, runs cold adoption + PreparedAgentStatus(fB), held before write.
        let claim_b = env.claim_ready(&env.am_b, &sandbox_id).await;
        let fence_b = claim_b.claim_fence();
        assert_eq!(fence_b, fence_a + 1);
        assert_eq!(claim_b.operation_id(), orig_op);
        assert_eq!(claim_b.originating_fence(), orig_fence);
        let b_claimed_doc = env.majority_doc(&sandbox_id).await;
        let (b_validated, b_release) = env.am_b.adapter.arm_hold_before_commit();
        let mut b_future = Box::pin(env.am_b.worker.run_claim(&env.am_b.store, claim_b));

        tokio::select! {
            res = &mut b_future => panic!("AM B finished before pre-commit hold: {res:?}"),
            _ = b_validated => {}
        }
        let b_validated_doc = env.majority_doc(&sandbox_id).await;
        assert_same_active_claim(&b_claimed_doc, &b_validated_doc);

        // Release AM A's held PreparedAgentStatus(fA): layer4-runtime MUST reject with prepared_agent_stale_fence!
        let _ = a_release.send(());
        let a_outcome = a_future.await;
        assert!(
            matches!(a_outcome, Err(SandboxStoreError::Conflict)),
            "stale AM A run_claim must hit Conflict at Mongo completion CAS, got {a_outcome:?}"
        );
        let a_wire_resps = env
            .am_a
            .proxy
            .telemetry
            .status_responses
            .lock()
            .unwrap()
            .clone();
        assert_eq!(
            a_wire_resps.len(),
            1,
            "exactly one status attempt (zero retries)"
        );
        let ResponseFrame::Failure(failure) = &a_wire_resps[0] else {
            panic!(
                "expected WireFailure prepared_agent_stale_fence, got {:?}",
                a_wire_resps[0]
            );
        };
        assert_eq!(failure.operation, WireOperation::PreparedAgentStatus);
        assert_eq!(failure.code, "prepared_agent_stale_fence");
        assert!(!failure.retryable);

        let a_adapter_results = env.am_a.adapter.status_results.lock().unwrap().clone();
        assert_eq!(a_adapter_results.len(), 1);
        assert!(
            matches!(&a_adapter_results[0], Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_stale_fence:")),
            "shipped CodexAdapter must classify stale fence as Rejected, got {:?}",
            a_adapter_results[0]
        );

        // Majority read BEFORE releasing B proves full post-renewal doc untouched and zero A commits.
        assert_eq!(env.majority_doc(&sandbox_id).await, b_validated_doc);
        assert_zero_side_effects(&env, &env.am_a, 1);

        // Release B -> single clean Ready -> Ready publication at fB preserving Ready baseline proofs.
        let _ = b_release.send(());
        b_future.await.unwrap();
        let final_doc = env.majority_doc(&sandbox_id).await;
        assert_preserved_ready_baseline(&ready_doc, &final_doc, ready_rev + 1, fence_b);
        assert_zero_side_effects(&env, &env.am_b, 0);
        eprintln!(
            "request_leg_lease_takeover sandbox_id={sandbox_id} fA={fence_a} fB={fence_b} wire_code={} a_outcome=Conflict rev={}->{}",
            failure.code,
            ready_rev,
            ready_rev + 1
        );
        env.cleanup().await;
    })
}

fn response_leg_lease_takeover_blocks_delayed_ok() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, _open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str().to_owned();
        let ready_rev = ready_doc.get_i64("revision").unwrap();

        // Arm response-leg barrier: layer4-runtime computes genuine Ok(PreparedAgentStatus(fA)), held on reply.
        let (a_replied, a_release) = env.am_a.proxy.arm_after_status();
        env.make_due(&sandbox_id).await;
        let claim_a = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_a = claim_a.claim_fence();
        let a_claimed_doc = env.majority_doc(&sandbox_id).await;
        let a_token: Document = a_claimed_doc.get_document("lease_token").unwrap().clone();

        let mut a_future = Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_a));

        tokio::select! {
            res = &mut a_future => panic!("AM A finished before reaching response barrier: {res:?}"),
            _ = a_replied => {}
        }
        let a_reply = env
            .am_a
            .proxy
            .telemetry
            .status_responses
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        let ResponseFrame::PreparedAgentStatus(expected_status) = a_reply else {
            panic!("expected genuine Ok PreparedAgentStatus(fA) on response leg, got {a_reply:?}");
        };
        assert_eq!(expected_status.authority_fence, fence_a);

        // Conditionally expire ONLY A's lease_until -> cold AM B claims fB = fA + 1, validates, held before commit.
        env.expire_claim_lease(&sandbox_id, ready_rev, &a_token)
            .await;
        let claim_b = env.claim_ready(&env.am_b, &sandbox_id).await;
        let fence_b = claim_b.claim_fence();
        assert_eq!(fence_b, fence_a + 1);
        let b_claimed_doc = env.majority_doc(&sandbox_id).await;
        let (b_validated, b_release) = env.am_b.adapter.arm_hold_before_commit();
        let mut b_future = Box::pin(env.am_b.worker.run_claim(&env.am_b.store, claim_b));

        tokio::select! {
            res = &mut b_future => panic!("AM B finished before pre-commit hold: {res:?}"),
            _ = b_validated => {}
        }
        let b_validated_doc = env.majority_doc(&sandbox_id).await;
        assert_same_active_claim(&b_claimed_doc, &b_validated_doc);

        // Release A's genuine byte-identical Ok reply -> adapter returns Ok(expected_status) AND Mongo CAS returns Conflict!
        let _ = a_release.send(());
        let a_outcome = a_future.await;
        assert!(
            matches!(a_outcome, Err(SandboxStoreError::Conflict)),
            "delayed genuine Ok reply must still fail with Conflict at Mongo CAS, got {a_outcome:?}"
        );
        let a_adapter_results = env.am_a.adapter.status_results.lock().unwrap().clone();
        assert_eq!(
            a_adapter_results.len(),
            1,
            "response-leg A must observe exactly one adapter result"
        );
        assert_eq!(
            a_adapter_results[0],
            Ok(expected_status),
            "response-leg A must reach stale CAS with the exact genuine Ok(PreparedAgentStatus)"
        );
        assert_eq!(env.majority_doc(&sandbox_id).await, b_validated_doc);
        assert_zero_side_effects(&env, &env.am_a, 1);

        // Release B -> single Ready -> Ready publication at fB preserving Ready baseline proofs.
        let _ = b_release.send(());
        b_future.await.unwrap();
        let final_doc = env.majority_doc(&sandbox_id).await;
        assert_preserved_ready_baseline(&ready_doc, &final_doc, ready_rev + 1, fence_b);
        assert_zero_side_effects(&env, &env.am_b, 0);
        eprintln!(
            "response_leg_lease_takeover sandbox_id={sandbox_id} fA={fence_a} fB={fence_b} a_adapter=Ok(fA) a_outcome=Conflict rev={}->{}",
            ready_rev,
            ready_rev + 1
        );
        env.cleanup().await;
    })
}

#[path = "native_prepared_cold_am_tests/receiver_recovery.rs"]
mod receiver_recovery;
