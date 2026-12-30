//! Frozen supervisor messages keep the reader and writer from drifting together.
use cma_sandbox_adapter::{
    stale_turn::{StaleTurnSeal, StaleTurnTarget},
    wire::{v4::StaleTurnStopRequest, RequestFrame},
    RuntimeOutputSource, RuntimeStartupPolicyObservation, RuntimeStatusRequest,
};
use serde_json::{json, Value};

fn target() -> Value {
    json!({
        "sandbox_id": "sandbox", "slot": "agent", "runtime": "runtime",
        "runtime_boot": "b".repeat(32), "runtime_generation": 12,
        "conversation_id": "conversation", "conversation_generation": 5,
        "command_id": "command", "operation_sequence": 3, "turn_sequence": 6,
        "writer_epoch": 8, "stream_id": "b7111111-1111-4111-8111-111111111111"
    })
}

#[test]
fn retained_status_does_not_invent_startup_policy_or_relax_home_identity() {
    let request = RuntimeStatusRequest {
        sandbox_id: "sandbox".into(),
        generation: 12,
        home_identity: "a".repeat(43),
    };
    assert_eq!(
        serde_json::to_value(RequestFrame::RuntimeStatus(request.clone())).unwrap(),
        json!({"t":"runtime_status","sandbox_id":"sandbox","generation":12,"home_identity":"a".repeat(43)})
    );
    let mut status = json!({
        "sandbox_id": "sandbox", "generation": 12, "home_identity": "a".repeat(43),
        "boot_id": "b".repeat(32), "installation_ready": true, "credential_ready": true,
        "restore_pending": false, "agent_processes": 1, "agent_process_restart": true
    });
    for enabled in [false, true] {
        let packet = json!({
            "runtime": status, "legacy_journal_recovery_enabled": enabled
        });
        let bytes = serde_json::to_vec(&packet).unwrap();
        let observation = RuntimeStartupPolicyObservation::decode(&bytes, &request)
            .unwrap()
            .unwrap();
        assert_eq!(observation.legacy_journal_recovery_enabled, enabled);
        assert!(observation.runtime.owner_watermark.is_none());
        assert!(!observation.runtime.exact_github_credential_route);
    }
    status["t"] = "runtime_status".into();
    let bytes = serde_json::to_vec(&status).unwrap();
    assert_eq!(
        RuntimeStartupPolicyObservation::decode(&bytes, &request).unwrap(),
        None
    );
    for (field, value) in [
        ("home_identity", json!("c".repeat(43))),
        ("owner_watermark", json!({"owner": true})),
        ("generation", json!(13)),
    ] {
        let mut changed = status.clone();
        changed[field] = value;
        let bytes = serde_json::to_vec(&changed).unwrap();
        assert!(RuntimeStartupPolicyObservation::decode(&bytes, &request).is_err());
    }
}

#[test]
fn retained_turn_requires_the_admitted_stop_and_exact_output_before_release() {
    let expected: StaleTurnTarget = serde_json::from_value(target()).unwrap();
    let key = "c".repeat(64);
    let request = StaleTurnStopRequest {
        rt_op_id: key.clone(),
        target: expected.clone(),
    };
    assert_eq!(
        serde_json::to_value(request).unwrap(),
        json!({"rt_op_id": key, "target": target()})
    );

    let source = json!({
        "stream_id": "b7111111-1111-4111-8111-111111111111", "cursor": 17,
        "native_conversation_id": "conversation", "payload_sha256": "d".repeat(64)
    });
    let mut receipt = json!({
        "version": 1, "target": target(),
        "prompt_id": "cma-prompt-v1-f0019fd342e8c8a471a28fd146c2ad943cd58b580968c9b6211992960c2a128f",
        "stop_receipt_id": "00000000000040008000000000000001",
        "output": {"position": "through", "source": source}
    });
    // The original supervisor generated its own receipt ID before keyed stops.
    let historical: StaleTurnSeal = serde_json::from_value(receipt.clone()).unwrap();
    assert!(historical.matches(&expected));
    assert!(!historical.matches_admitted_stop(&expected, &key));

    receipt["stop_receipt_id"] = key.clone().into();
    let seal: StaleTurnSeal = serde_json::from_value(receipt).unwrap();
    assert!(seal.matches_admitted_stop(&expected, &key));
    let mut durable: RuntimeOutputSource = serde_json::from_value(source).unwrap();
    assert!(seal.matches_durable_output(Some(&durable)));
    durable.cursor -= 1;
    assert!(!seal.matches_durable_output(Some(&durable)));
    let mut replacement = expected.clone();
    replacement.runtime_boot = "a".repeat(32);
    assert!(!seal.matches_admitted_stop(&replacement, &key));
    let mut next = expected;
    next.turn_sequence += 1;
    assert!(!seal.matches_admitted_stop(&next, &key));
}
