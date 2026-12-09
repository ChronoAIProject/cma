//! Fences compare every retained field as well as the separate transport version.
use super::{
    storage,
    test_support::{acknowledge_no_effect, fixture, supported, Setup},
    tool_reply_store::{Admission, Kind, ReplyStore},
    DispatchOutcome, ExecutionError,
};
use serde_json::{json, Value};

#[tokio::test]
async fn execution_guard_rejects_same_version_changes_but_accepts_equivalent_json() {
    let setup = Setup::new(supported()).await;
    let DispatchOutcome::Replay {
        mut lease,
        response_id,
        ..
    } = setup.dispatch().await.unwrap()
    else {
        panic!("accepted execution");
    };
    acknowledge_no_effect(&setup, &mut lease, &response_id, 0, false).await;
    setup.journal().guard(&lease).await.unwrap();
    assert!(lease.verified.lock().unwrap().is_some());
    let id = &setup.target().id;
    let original = setup.server.memory.rows.lock().unwrap()[id].clone();
    for (pointer, replacement) in [
        ("/request_hash", json!("changed")),
        ("/ownership/claim", json!("changed")),
        ("/ownership/epoch", json!(99)),
        ("/ownership/until", json!(fixture::NOW + 60)),
        ("/body/hash", json!("changed")),
        ("/body/chunks/0", json!("changed")),
        ("/phase/response_id", json!("resp_other")),
        ("/phase/durable_cursor", json!(1)),
        ("/delivery/effect_hash", json!("changed")),
        ("/delivery/terminal", json!(true)),
        ("/deadline_ms", json!(0)),
        ("/accepted_at_ms", json!(0)),
    ] {
        setup.server.change(id, |value| {
            *value.pointer_mut(pointer).unwrap() = replacement;
        });
        assert_eq!(
            setup.journal().guard(&lease).await,
            Err(ExecutionError::LostLease),
            "{pointer}"
        );
        setup
            .server
            .memory
            .rows
            .lock()
            .unwrap()
            .insert(id.clone(), original.clone());
    }
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .get_mut(id)
        .unwrap()
        .version += 1;
    assert_eq!(
        setup.journal().guard(&lease).await,
        Err(ExecutionError::LostLease)
    );
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .insert(id.clone(), original);
    rewrite_pretty(&setup, id);
    setup.journal().guard(&lease).await.unwrap();
}

#[tokio::test]
async fn reply_guard_checks_attempt_fields_and_transport_version() {
    let setup = Setup::new(supported()).await;
    let store = ReplyStore(setup.journal().clone(), None);
    let Admission::Claimed(claim) = store
        .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
        .await
        .unwrap()
    else {
        panic!("owned reply");
    };
    let id = storage::identifier(&("ordinary-route-reply-guard-v1", &setup.target().id));
    let original = setup.server.memory.rows.lock().unwrap()[&id].clone();
    for (pointer, replacement) in [
        ("/request_hash", json!("changed")),
        ("/confirmed_tool", json!(true)),
        ("/closed", json!(true)),
        ("/tool/claim", json!("changed")),
        ("/tool/operation", json!("b".repeat(64))),
        ("/tool/until", json!(fixture::NOW + 60)),
    ] {
        setup.server.change(&id, |value| {
            *value.pointer_mut(pointer).unwrap() = replacement;
        });
        assert_eq!(
            store.guard(&claim).await,
            Err(ExecutionError::LostLease),
            "{pointer}"
        );
        setup
            .server
            .memory
            .rows
            .lock()
            .unwrap()
            .insert(id.clone(), original.clone());
    }
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .version += 1;
    assert_eq!(store.guard(&claim).await, Err(ExecutionError::LostLease));
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .insert(id.clone(), original);
    rewrite_pretty(&setup, &id);
    store.guard(&claim).await.unwrap();
}

fn rewrite_pretty(setup: &Setup, id: &str) {
    let mut rows = setup.server.memory.rows.lock().unwrap();
    let row = rows.get_mut(id).unwrap();
    let bytes = cmaeg_core::seal::open_interaction(&fixture::keys(), id, &row.blob)
        .unwrap()
        .payload;
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    row.blob = cmaeg_core::seal::seal_interaction(
        &fixture::keys(),
        id,
        &serde_json::to_vec_pretty(&value).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn verified_guard_still_reads_storage_and_checks_keys_and_local_state() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::sync::{atomic::Ordering, Arc};

    let setup = Setup::new(supported()).await;
    let lease = setup.prepared().await;
    let id = &setup.target().id;
    setup.journal().guard(&lease).await.unwrap();
    assert!(lease.verified.lock().unwrap().is_some());
    let reads = setup.server.memory.interaction_reads.lock().unwrap()[id];
    setup.journal().guard(&lease).await.unwrap();
    setup.journal().guard(&lease).await.unwrap();
    assert_eq!(
        setup.server.memory.interaction_reads.lock().unwrap()[id],
        reads + 2
    );

    let mut changed = lease.clone();
    changed.state.request_hash = "changed".into();
    assert_eq!(
        setup.journal().guard(&changed).await,
        Err(ExecutionError::LostLease)
    );
    setup.journal().guard(&lease).await.unwrap();

    let mut journal = setup.journal().clone();
    journal.keys = Arc::new(
        cmaeg_core::seal::MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([9; 32]))).unwrap(),
    );
    assert_eq!(journal.guard(&lease).await, Err(ExecutionError::Corrupt));
    journal.keys = Arc::new(fixture::keys());
    journal.guard(&lease).await.unwrap();

    setup
        .server
        .memory
        .unavailable_reads
        .store(1, Ordering::SeqCst);
    assert_eq!(
        journal.guard(&lease).await,
        Err(ExecutionError::Unavailable)
    );
    setup.server.memory.rows.lock().unwrap().remove(id);
    assert_eq!(journal.guard(&lease).await, Err(ExecutionError::LostLease));
}

#[tokio::test]
async fn verified_guard_rejects_corrupted_ciphertext_and_expiry_during_a_fresh_read() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let setup = Setup::new(supported()).await;
    let lease = setup.prepared().await;
    let id = &setup.target().id;
    setup.journal().guard(&lease).await.unwrap();
    let original = setup.server.memory.rows.lock().unwrap()[id].clone();
    {
        let mut rows = setup.server.memory.rows.lock().unwrap();
        *rows.get_mut(id).unwrap().blob.last_mut().unwrap() ^= 1;
    }
    assert_eq!(
        setup.journal().guard(&lease).await,
        Err(ExecutionError::Corrupt)
    );
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .insert(id.clone(), original);
    setup.journal().guard(&lease).await.unwrap();
    let mut journal = setup.journal().clone();
    let calls = AtomicUsize::new(0);
    let until = lease.state.ownership.until;
    journal.clock = Arc::new(move || {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            until - 1
        } else {
            until
        }
    });
    assert_eq!(journal.guard(&lease).await, Err(ExecutionError::LostLease));
}
