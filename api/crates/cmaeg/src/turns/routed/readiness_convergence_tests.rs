use super::{
    delivery_gate::DeliveryGate,
    delivery_tests::{accepted, command, lane},
    test_support::{fixture, supported, Setup},
    *,
};
use crate::delivery::{durable::receipt_for, gate::SendGate, intents::DeliveryOutcome};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;

fn ack_marker_id(target_id: &str) -> String {
    storage::identifier(&("routed_readiness_acknowledgement_v1", target_id))
}

#[tokio::test]
async fn readiness_ack_pre_attempt_cancel_writes_no_marker_in_both_modes() {
    for during_preparation in [false, true] {
        let setup = Setup::with_request(
            supported(),
            fixture::request(
                |v| v["reply"]["ack_after_ms"] = serde_json::json!(100),
                fixture::message("ack-cancel"),
            ),
        )
        .await;
        let lease = accepted(&setup).await;
        let (delivery, mut rx) = lane(&setup);
        let dispatcher = Dispatcher::new(
            setup.server.store(),
            setup.journal().clone(),
            setup.current.clone(),
            setup.port.clone(),
        )
        .with_readiness_acknowledgement(
            delivery.coordinator,
            "Working on it...",
            during_preparation,
        );
        let (res, ()) = tokio::join!(
            dispatcher.acknowledge_progress(&setup.plan.identity, &setup.target().id, &lease),
            async {
                let reply = tokio::time::timeout(Duration::from_secs(5), command(&mut rx))
                    .await
                    .expect("ack command enqueued");
                // Cancel before transport ever calls gate.attempt()!
                assert!(
                    !setup
                        .server
                        .memory
                        .rows
                        .lock()
                        .unwrap()
                        .contains_key(&ack_marker_id(&setup.target().id)),
                    "marker must NOT be written eagerly before attempt() (during_preparation={during_preparation})"
                );
                assert!(
                    !reply.gate.commit(),
                    "commit before attempt() must fail for ack gate"
                );
                reply
                    .receipt
                    .send(receipt_for(DeliveryOutcome::Rejected {
                        reason: "cancelled_before_attempt".into(),
                    }))
                    .unwrap();
            }
        );
        res.unwrap();
        assert!(
            !setup
                .server
                .memory
                .rows
                .lock()
                .unwrap()
                .contains_key(&ack_marker_id(&setup.target().id)),
            "pre-attempt cancellation must leave 0 marker rows (during_preparation={during_preparation})"
        );
    }
}

#[tokio::test]
async fn readiness_ack_fences_competing_workers_and_converges_both_modes() {
    for during_preparation in [false, true] {
        let setup = Setup::with_request(
            supported(),
            fixture::request(
                |v| v["reply"]["ack_after_ms"] = serde_json::json!(100),
                fixture::message("ack-race"),
            ),
        )
        .await;
        let lease = accepted(&setup).await;
        let version = setup.current.channel.lock().unwrap().version;
        let id = ack_marker_id(&setup.target().id);
        let gate_a = DeliveryGate::new(
            setup.journal().clone(),
            &lease,
            setup.current.clone(),
            setup.plan.clone(),
            setup.target().clone(),
            version,
            None,
        )
        .with_acknowledgement_attempt(id.clone(), "routed_readiness_acknowledgement_v1");
        let gate_b = DeliveryGate::new(
            setup.journal().clone(),
            &lease,
            setup.current.clone(),
            setup.plan.clone(),
            setup.target().clone(),
            version,
            None,
        )
        .with_acknowledgement_attempt(id.clone(), "routed_readiness_acknowledgement_v1");
        setup.server.synchronize_next_two_writes();
        let (a, b) = tokio::join!(gate_a.attempt(), gate_b.attempt());
        assert_eq!(
            usize::from(a.is_ok()) + usize::from(b.is_ok()),
            1,
            "exactly one competing replica may win the ack marker (during_preparation={during_preparation})"
        );
        if a.is_ok() {
            assert!(gate_a.commit());
            assert!(!gate_b.commit());
        } else {
            assert!(gate_b.commit());
            assert!(!gate_a.commit());
        }
    }
}

#[tokio::test]
async fn ack_arm_guard_poisons_on_failure_and_cancel_and_commit_never_blocks_on_contention() {
    // 1. Failed / lost-ACK write poisons ArmGuard so retry is refused.
    for store_before_fault in [false, true] {
        let setup = Setup::new(supported()).await;
        let lease = accepted(&setup).await;
        let id = ack_marker_id(&setup.target().id);
        let gate = DeliveryGate::new(
            setup.journal().clone(),
            &lease,
            setup.current.clone(),
            setup.plan.clone(),
            setup.target().clone(),
            setup.current.channel.lock().unwrap().version,
            None,
        )
        .with_acknowledgement_attempt(id.clone(), "routed_readiness_acknowledgement_v1");
        setup
            .server
            .fault(id.clone(), store_before_fault, store_before_fault);
        assert!(gate.attempt().await.is_err());
        assert!(!gate.commit());
        assert!(
            gate.attempt().await.is_err(),
            "poisoned ack ArmGuard must refuse retry"
        );
    }

    // 2. Contended ArmGuard: commit() returns false synchronously without blocking;
    // cancelling mid-await leaves ArmGuard poisoned!
    let setup = Setup::new(supported()).await;
    let lease = accepted(&setup).await;
    let id = ack_marker_id(&setup.target().id);
    let gate = DeliveryGate::new(
        setup.journal().clone(),
        &lease,
        setup.current.clone(),
        setup.plan.clone(),
        setup.target().clone(),
        setup.current.channel.lock().unwrap().version,
        None,
    )
    .with_acknowledgement_attempt(id.clone(), "routed_readiness_acknowledgement_v1");
    let start = Arc::new(Notify::new());
    let hook_fired = Arc::new(AtomicBool::new(false));
    let commit_while_contended = Arc::new(AtomicBool::new(true));
    let abort_slot: Arc<Mutex<Option<tokio::task::AbortHandle>>> = Arc::new(Mutex::new(None));
    let gate_hook = gate.clone();
    let hook_fired_tx = hook_fired.clone();
    let contended_tx = commit_while_contended.clone();
    let abort_hook = abort_slot.clone();
    *setup.server.memory.after_write.lock().unwrap() = Some(Arc::new(move || {
        // Worker is deterministically awaiting write_fenced() response while holding ArmGuard's mutex.
        contended_tx.store(gate_hook.commit(), Ordering::SeqCst);
        hook_fired_tx.store(true, Ordering::SeqCst);
        if let Some(handle) = abort_hook.lock().unwrap().take() {
            handle.abort();
        }
    }));
    let gate_task = gate.clone();
    let start_rx = start.clone();
    let worker = tokio::spawn(async move {
        start_rx.notified().await;
        gate_task.attempt().await
    });
    *abort_slot.lock().unwrap() = Some(worker.abort_handle());
    start.notify_one();
    let joined = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .expect("worker must be aborted deterministically inside write_fenced");
    assert!(
        matches!(joined, Err(err) if err.is_cancelled()),
        "worker must terminate via cancellation before arm_once finishes"
    );
    assert!(hook_fired.load(Ordering::SeqCst));
    assert!(
        !commit_while_contended.load(Ordering::SeqCst),
        "synchronous commit() must return false without blocking while ArmGuard mutex is held"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(5), gate.attempt())
            .await
            .expect("poisoned retry must not block")
            .is_err(),
        "cancelled ack attempt must stay poisoned"
    );
    assert!(!gate.commit());
}

#[tokio::test]
async fn ack_post_await_live_refuses_send_and_ordinary_gate_still_allows_commit_first() {
    // 1. Post-await live() loss on ack gate refuses attempt() and commit().
    let setup = Setup::new(supported()).await;
    let lease = accepted(&setup).await;
    let id = ack_marker_id(&setup.target().id);
    let gate = DeliveryGate::new(
        setup.journal().clone(),
        &lease,
        setup.current.clone(),
        setup.plan.clone(),
        setup.target().clone(),
        setup.current.channel.lock().unwrap().version,
        None,
    )
    .with_acknowledgement_attempt(id, "routed_readiness_acknowledgement_v1");
    let clock = setup.server.memory.clock.clone();
    *setup.server.memory.after_write.lock().unwrap() = Some(Arc::new(move || {
        clock.fetch_add(100, Ordering::SeqCst);
    }));
    let res = gate.attempt().await;
    *setup.server.memory.after_write.lock().unwrap() = None;
    assert!(
        res.is_err(),
        "post-await live() loss must refuse ack attempt"
    );
    assert!(!gate.commit());

    // 2. Ordinary DeliveryGate (acknowledgement_attempt == None) preserves Category B commit-before-attempt!
    let setup_ordinary = Setup::new(supported()).await;
    let lease_ordinary = accepted(&setup_ordinary).await;
    let ordinary = DeliveryGate::new(
        setup_ordinary.journal().clone(),
        &lease_ordinary,
        setup_ordinary.current.clone(),
        setup_ordinary.plan.clone(),
        setup_ordinary.target().clone(),
        setup_ordinary.current.channel.lock().unwrap().version,
        None,
    );
    assert!(
        ordinary.commit(),
        "ordinary DeliveryGate without acknowledgement_attempt must allow Category B commit()"
    );
    assert!(ordinary.attempt().await.is_ok());
}
