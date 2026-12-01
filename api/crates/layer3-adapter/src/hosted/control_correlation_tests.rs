use super::*;

fn stop() -> (HostedMutation, v4::StopAgentResponse) {
    let slot = crate::AgentSlot::new("agent-1");
    let operation = "a".repeat(64);
    let request = crate::wire::FencedRequest::new(
        7,
        v4::StopAgentPayload {
            rt_op_id: operation.clone(),
            slot: slot.clone(),
        },
    );
    let receipt = crate::wire::FencedReceipt::new(
        7,
        v4::StopAgentReceipt {
            rt_op_id: operation,
            slot,
            live_processes: 0,
        },
    );
    (HostedMutation::Stop(request), receipt)
}

#[test]
fn typed_stop_reply_must_match_the_exact_replay_identity() {
    let (request, exact) = stop();
    validate_mutation(&request, &HostedMutationReceipt::Stop(exact.clone())).unwrap();
    let mut other = exact.clone();
    other.receipt.rt_op_id = "b".repeat(64);
    assert!(validate_mutation(&request, &HostedMutationReceipt::Stop(other)).is_err());
    let mut stale = exact;
    stale.authority_fence -= 1;
    assert!(validate_mutation(&request, &HostedMutationReceipt::Stop(stale)).is_err());
}

#[test]
fn stop_requires_exact_slot_and_physical_process_zero() {
    let (request, exact) = stop();
    let mut wrong_slot = exact.clone();
    wrong_slot.receipt.slot = crate::AgentSlot::new("other");
    assert!(validate_mutation(&request, &HostedMutationReceipt::Stop(wrong_slot)).is_err());
    let mut live = exact.clone();
    live.receipt.live_processes = 1;
    assert!(validate_mutation(&request, &HostedMutationReceipt::Stop(live)).is_err());
    let wrong_operation = HostedMutationReceipt::PurgeSlot(crate::wire::FencedReceipt::new(
        exact.authority_fence,
        v4::PurgeAgentSlotReceipt {
            rt_op_id: exact.receipt.rt_op_id,
            slot: exact.receipt.slot,
        },
    ));
    assert!(validate_mutation(&request, &wrong_operation).is_err());
}

#[test]
fn contract_four_decoders_refuse_retired_archive_operations() {
    for tag in [
        "checkpoint",
        "checkpoint_for_teardown",
        "resume_checkpoint_writers",
        "bootstrap_restore",
        "restore",
    ] {
        let frame = serde_json::json!({ "t": tag, "d": {} });
        for error in [
            serde_json::from_value::<crate::wire::RequestFrame>(frame.clone()).unwrap_err(),
            serde_json::from_value::<v4::ControlRequest>(frame).unwrap_err(),
        ] {
            assert!(error
                .to_string()
                .contains(&format!("unknown variant `{tag}`")));
        }
    }
}
