use std::{sync::Arc, time::Duration};

use cma_conversation_service::runtime_update_wake::{
    OutboundRefusal, RuntimeUpdateAdmissionHint, RuntimeUpdateHandoff,
};
use layer2_core::SandboxId;

fn hint(request: &str) -> RuntimeUpdateAdmissionHint {
    RuntimeUpdateAdmissionHint {
        sandbox_id: SandboxId("sandbox-retained".into()),
        request_id: request.into(),
    }
}

#[tokio::test(start_paused = true)]
async fn duplicate_at_capacity_wakes_without_adding_a_second_hint() {
    let handoff = RuntimeUpdateHandoff::default();
    let notify = handoff.wake();
    assert!(handoff.enqueue_local(hint("first")));
    for position in 1..1024 {
        assert!(handoff.enqueue_local(hint(&format!("request-{position}"))));
    }
    notify.notified().await;
    assert!(!handoff.enqueue_local(hint("overflow")));
    assert!(tokio::time::timeout(Duration::ZERO, notify.notified())
        .await
        .is_err());
    assert!(handoff.enqueue_local(hint("first")));
    notify.notified().await;

    let received = handoff.drain();
    assert_eq!(received.len(), 1024);
    assert_eq!(received.first(), Some(&hint("first")));
    assert_eq!(received.last(), Some(&hint("request-1023")));
    assert!(handoff.enqueue_local(hint("first")));
    assert_eq!(handoff.drain(), vec![hint("first")]);
}

#[test]
fn outbound_reservation_coalesces_and_removes_only_its_own_key() {
    let handoff = Arc::new(RuntimeUpdateHandoff::default());
    let key = |peer: &str, request: &str| {
        let hint = hint(request);
        (peer.to_owned(), hint.sandbox_id, hint.request_id)
    };
    let ignore = |_| {};
    let first = handoff
        .reserve_outbound(key("peer-a", "first"), 2, 1, ignore)
        .ok()
        .unwrap();
    let second = handoff
        .reserve_outbound(key("peer-b", "first"), 2, 1, ignore)
        .ok()
        .unwrap();
    let mut refusals = Vec::new();
    let same = handoff.reserve_outbound(key("peer-a", "first"), 2, 1, |r| refusals.push(r));
    assert_eq!(same.err(), Some(OutboundRefusal::Coalesced));
    let full = handoff.reserve_outbound(key("peer-a", "second"), 2, 1, |r| refusals.push(r));
    assert_eq!(full.err(), Some(OutboundRefusal::Full));
    assert_eq!(
        refusals,
        [OutboundRefusal::Coalesced, OutboundRefusal::Full]
    );

    drop(second);
    let per_peer = handoff.reserve_outbound(key("peer-a", "second"), 2, 1, ignore);
    assert_eq!(per_peer.err(), Some(OutboundRefusal::Full));
    let different_peer = handoff.reserve_outbound(key("peer-b", "second"), 2, 1, ignore);
    assert!(different_peer.is_ok());
    drop(first);
    assert!(handoff
        .reserve_outbound(key("peer-a", "first"), 2, 1, ignore)
        .is_ok());
}

#[test]
fn runtime_wake_hint_keeps_exact_json_shape() {
    let hint = hint("queued-request");
    let json = r#"{"sandbox_id":"sandbox-retained","request_id":"queued-request"}"#;
    assert_eq!(serde_json::to_string(&hint).unwrap(), json);
    assert_eq!(
        serde_json::from_str::<RuntimeUpdateAdmissionHint>(json).unwrap(),
        hint
    );
    assert!(serde_json::from_str::<RuntimeUpdateAdmissionHint>(
        r#"{"sandbox_id":"sandbox-retained","request_id":"queued-request","other":true}"#
    )
    .is_err());
}
