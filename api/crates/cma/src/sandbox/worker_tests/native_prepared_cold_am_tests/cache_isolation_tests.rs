//! Tests that Prepared Ready ignores cached attachment receipts and requires durable Open proof.
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::Command;

use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::{RequestFrame, ResponseFrame, WireOperation};
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationId, RuntimeHandle, RuntimeStatusRequest,
};

use super::fixture::{expected_status_request, run_in_fixture_thread, ColdAmEnv};
use super::{assert_preserved_ready_baseline, assert_zero_side_effects, expected_open_op};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
fn native_prepared_ready_same_am_ignores_attachment_receipt_cache() {
    run_in_fixture_thread("prepared-ready-same-am-cache", || {
        run_same_am_ignores_attachment_receipt_cache()
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
fn native_prepared_ready_rejects_missing_durable_open_with_cached_receipt() {
    run_in_fixture_thread("prepared-ready-missing-open", || {
        run_rejects_missing_durable_open_with_cached_receipt()
    });
}

fn run_same_am_ignores_attachment_receipt_cache() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str().to_owned();
        let ready_rev = ready_doc.get_i64("revision").unwrap();
        let runtime = ready_record.runtime.as_ref().unwrap();
        let handle = RuntimeHandle::new(&runtime.runtime_id);
        let boot_id = runtime.boot_id.as_deref().unwrap().to_owned();
        let slot = AgentSlot::new(ready_record.workspaces[0].agents[0].id.as_str());
        let conversation = ConversationId::new(
            ready_record.workspaces[0].agents[0]
                .conversation_id
                .as_deref()
                .unwrap(),
        );

        let cached = env
            .am_a
            .provider_transport
            .cached_attachment_receipt(&handle, &slot)
            .await
            .expect("production Open path must populate provider attachment_receipts cache");
        assert_eq!(cached.runtime, handle);
        assert_eq!(cached.slot, slot);
        assert_eq!(cached.boot_id, boot_id);
        assert_eq!(cached.rt_op_id, open_receipt.rt_op_id);
        assert_eq!(cached.conversation_id, open_receipt.conversation_id);
        assert_eq!(cached.conversation_id, conversation);

        // Subcase 1: remove target attachment receipt from AM A's provider cache and verify absence.
        let removed = env
            .am_a
            .provider_transport
            .remove_attachment_receipt(&handle, &slot)
            .await;
        assert_eq!(removed.as_ref(), Some(&cached));
        assert!(
            env.am_a
                .provider_transport
                .cached_attachment_receipt(&handle, &slot)
                .await
                .is_none(),
            "cache entry must be absent before Subcase 1 probe"
        );

        env.make_due(&sandbox_id).await;
        let claim_1 = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_1 = claim_1.claim_fence();
        let expected_op = expected_open_op(
            &sandbox_id,
            claim_1.operation_id(),
            claim_1.originating_fence(),
        );
        assert_eq!(open_receipt.rt_op_id, expected_op);
        Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_1))
            .await
            .unwrap();

        assert_eq!(
            env.am_a
                .provider_transport
                .attachment_identity_lookup_count(&handle, &slot),
            0,
            "same-AM Ready check must not call attachment_identity (Subcase 1)"
        );
        {
            let reqs = env.am_a.proxy.telemetry.status_requests.lock().unwrap();
            let resps = env.am_a.proxy.telemetry.status_responses.lock().unwrap();
            assert_eq!(reqs.len(), 1);
            assert_eq!(resps.len(), 1);
            assert_eq!(
                reqs[0],
                expected_status_request(&ready_record, &expected_op, fence_1)
            );
            let ResponseFrame::PreparedAgentStatus(reply) = &resps[0] else {
                panic!(
                    "expected PreparedAgentStatus echo in Subcase 1, got {:?}",
                    resps[0]
                );
            };
            reply.validate_for(&reqs[0]).unwrap();
        }
        let after_1 = env.majority_doc(&sandbox_id).await;
        assert_preserved_ready_baseline(&ready_doc, &after_1, ready_rev + 1, fence_1);
        assert_zero_side_effects(&env, &env.am_a, 1);

        // Subcase 2: poison AM A's cache under the exact same key with a different conversation ID.
        let poisoned = HostedAttachmentIdentity {
            conversation_id: ConversationId::new("conv-poisoned-stale-cache"),
            ..cached.clone()
        };
        assert_ne!(poisoned.conversation_id, conversation);
        env.am_a
            .provider_transport
            .insert_attachment_receipt(&handle, &slot, poisoned.clone())
            .await;
        assert_eq!(
            env.am_a
                .provider_transport
                .cached_attachment_receipt(&handle, &slot)
                .await
                .as_ref(),
            Some(&poisoned),
            "poisoned receipt must be present immediately before Subcase 2 probe"
        );

        env.make_due(&sandbox_id).await;
        let claim_2 = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_2 = claim_2.claim_fence();
        assert_eq!(fence_2, fence_1 + 1);
        Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_2))
            .await
            .unwrap();

        assert_eq!(
            env.am_a
                .provider_transport
                .attachment_identity_lookup_count(&handle, &slot),
            0,
            "same-AM Ready check must not call attachment_identity (Subcase 2)"
        );
        {
            let reqs = env.am_a.proxy.telemetry.status_requests.lock().unwrap();
            let resps = env.am_a.proxy.telemetry.status_responses.lock().unwrap();
            assert_eq!(reqs.len(), 2);
            assert_eq!(resps.len(), 2);
            assert_eq!(
                reqs[1],
                expected_status_request(&ready_record, &expected_op, fence_2)
            );
            let ResponseFrame::PreparedAgentStatus(reply) = &resps[1] else {
                panic!(
                    "expected PreparedAgentStatus echo in Subcase 2, got {:?}",
                    resps[1]
                );
            };
            reply.validate_for(&reqs[1]).unwrap();
        }
        let after_2 = env.majority_doc(&sandbox_id).await;
        assert_preserved_ready_baseline(&ready_doc, &after_2, ready_rev + 2, fence_2);
        assert_zero_side_effects(&env, &env.am_a, 1);

        eprintln!(
            "native_prepared_ready_same_am_ignores_attachment_receipt_cache sandbox_id={sandbox_id} f1={fence_1} f2={fence_2} rev={}->{}->{} lookups=0",
            ready_rev,
            ready_rev + 1,
            ready_rev + 2
        );
        env.cleanup().await;
    })
}

fn run_rejects_missing_durable_open_with_cached_receipt() -> Pin<Box<dyn Future<Output = ()> + Send>>
{
    Box::pin(async {
        let env = Box::pin(ColdAmEnv::start()).await;
        let (ready_record, open_receipt, ready_doc) = Box::pin(env.prepare_to_ready()).await;
        let sandbox_id = ready_record.id.as_str().to_owned();
        let ready_rev = ready_doc.get_i64("revision").unwrap();
        let runtime = ready_record.runtime.as_ref().unwrap();
        let handle = RuntimeHandle::new(&runtime.runtime_id);
        let boot_id = runtime.boot_id.as_deref().unwrap().to_owned();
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

        let proc = env.runtime_process();
        #[derive(serde::Serialize)]
        struct AgentSlotScope<'a> {
            kind: &'static str,
            workspace: &'a str,
            slot: &'a str,
        }
        let scope_json = serde_json::to_string(&AgentSlotScope {
            kind: "agent_slot",
            workspace: &workspace_id,
            slot: slot.as_str(),
        })
        .unwrap();
        let db_path = proc.ledger_db_path();
        assert_eq!(
            sqlite_open_receipt_boot(&db_path, &scope_json, &open_receipt.rt_op_id).as_deref(),
            Some(boot_id.as_str()),
            "Layer 4 ledger must hold the accepted open_agent_complete receipt before deletion"
        );
        let cached = env
            .am_a
            .provider_transport
            .cached_attachment_receipt(&handle, &slot)
            .await
            .expect("provider attachment cache must hold the accepted Open receipt");
        assert_eq!(cached.boot_id, boot_id);
        assert_eq!(cached.rt_op_id, open_receipt.rt_op_id);
        assert_eq!(cached.conversation_id, conversation);

        let (a_reached, a_release) = env.am_a.proxy.arm_before_status();
        env.make_due(&sandbox_id).await;
        let claim_a = env.claim_ready(&env.am_a, &sandbox_id).await;
        let fence_a = claim_a.claim_fence();
        let mut a_future = Box::pin(env.am_a.worker.run_claim(&env.am_a.store, claim_a));

        tokio::select! {
            res = &mut a_future => panic!("AM A finished before request barrier: {res:?}"),
            _ = a_reached => {}
        }

        // Delete exactly one accepted mutation_receipts row and verify absence while cache & bridge remain intact.
        let deleted = sqlite_delete_open_receipt(&db_path, &scope_json, &open_receipt.rt_op_id);
        assert_eq!(
            deleted, 1,
            "must delete exactly one accepted open_agent_complete row"
        );
        assert!(
            sqlite_open_receipt_boot(&db_path, &scope_json, &open_receipt.rt_op_id).is_none(),
            "deleted receipt must read back absent"
        );
        let ResponseFrame::RuntimeStatus(live_rt) = proc
            .raw_control(&RequestFrame::RuntimeStatus(RuntimeStatusRequest {
                sandbox_id: sandbox_id.clone(),
                generation: 1,
                home_identity: home_identity.clone(),
            }))
            .await
        else {
            panic!("expected healthy RuntimeStatus");
        };
        assert_eq!(live_rt.boot_id, boot_id);
        assert_eq!(live_rt.agent_processes, 1);
        assert!(live_rt.installation_ready && !live_rt.credential_ready);
        assert_eq!(
            env.am_a
                .provider_transport
                .cached_attachment_receipt(&handle, &slot)
                .await
                .as_ref(),
            Some(&cached),
            "provider cache entry must still hold original identity while probe is held"
        );

        let _ = a_release.send(());
        a_future.await.unwrap();

        let reqs = env
            .am_a
            .proxy
            .telemetry
            .status_requests
            .lock()
            .unwrap()
            .clone();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0],
            expected_status_request(&ready_record, &open_receipt.rt_op_id, fence_a)
        );
        let resps = env
            .am_a
            .proxy
            .telemetry
            .status_responses
            .lock()
            .unwrap()
            .clone();
        assert_eq!(resps.len(), 1);
        let ResponseFrame::Failure(failure) = &resps[0] else {
            panic!(
                "expected WireFailure prepared_agent_unavailable, got {:?}",
                resps[0]
            );
        };
        assert_eq!(failure.operation, WireOperation::PreparedAgentStatus);
        assert_eq!(failure.code, "prepared_agent_unavailable");
        assert_eq!(
            failure.detail,
            "prepared open receipt is absent for this slot"
        );
        assert!(!failure.retryable);

        let adapter_results = env.am_a.adapter.status_results.lock().unwrap().clone();
        assert_eq!(adapter_results.len(), 1);
        assert!(
            matches!(&adapter_results[0], Err(AdapterError::Rejected(msg)) if msg.starts_with("prepared_agent_unavailable:")),
            "expected Rejected(prepared_agent_unavailable), got {:?}",
            adapter_results[0]
        );
        assert_eq!(
            env.am_a
                .provider_transport
                .attachment_identity_lookup_count(&handle, &slot),
            0,
            "missing durable Open must not fall back to attachment_identity cache lookup"
        );
        assert_zero_side_effects(&env, &env.am_a, 1);

        let final_doc = env.majority_doc(&sandbox_id).await;
        assert_eq!(final_doc.get_str("state").unwrap(), "retiring");
        assert_eq!(final_doc.get_i64("revision").unwrap(), ready_rev + 1);
        assert_eq!(
            final_doc
                .get_document("lease_token")
                .unwrap()
                .get_i64("fence")
                .unwrap(),
            fence_a as i64
        );
        assert_eq!(
            env.am_a
                .provider_transport
                .cached_attachment_receipt(&handle, &slot)
                .await
                .as_ref(),
            Some(&cached),
            "provider cache must still contain original receipt at worker completion before retirement runs"
        );

        eprintln!(
            "native_prepared_ready_rejects_missing_durable_open_with_cached_receipt sandbox_id={sandbox_id} fA={fence_a} wire_code={} state=retiring rev={}->{} cache_intact=true lookups=0",
            failure.code,
            ready_rev,
            ready_rev + 1
        );
        env.cleanup().await;
    })
}

fn sqlite_open_receipt_boot(db: &Path, scope: &str, op: &str) -> Option<String> {
    let script = r#"
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
row = conn.execute(
    "SELECT boot_id FROM mutation_receipts WHERE scope = ? AND operation = ? AND action = 'open_agent_complete' AND state = 2",
    (sys.argv[2], sys.argv[3]),
).fetchone()
if row is not None and row[0] is not None:
    print(row[0], end="")
"#;
    let out = Command::new("/usr/bin/python3")
        .args(["-c", script, db.to_str().unwrap(), scope, op])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sqlite query failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    (!text.is_empty()).then_some(text)
}

fn sqlite_delete_open_receipt(db: &Path, scope: &str, op: &str) -> usize {
    let script = r#"
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
cur = conn.execute(
    "DELETE FROM mutation_receipts WHERE scope = ? AND operation = ? AND action = 'open_agent_complete' AND state = 2",
    (sys.argv[2], sys.argv[3]),
)
conn.commit()
print(cur.rowcount, end="")
"#;
    let out = Command::new("/usr/bin/python3")
        .args(["-c", script, db.to_str().unwrap(), scope, op])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sqlite delete failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}
