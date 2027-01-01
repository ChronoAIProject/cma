use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;
use cma_sandbox_adapter::{
    hosted_native_http_lane::NativeHttpLane,
    hosted_provider_endpoint_policy::ProviderMutationRoute, hosted_provider_open_policy::*,
};

#[test]
fn original_dispatch_and_owner_admission() {
    use ProviderMutationRoute::*;
    assert!(forget_unadmitted_open(false, None, 6));
    assert!(forget_unadmitted_open(true, Some(7), 6));
    assert!(!forget_unadmitted_open(true, Some(6), 6));
    assert!(!forget_unadmitted_open(true, None, 6));
    assert!(open_uses_sandbox_owner(false, Bootstrap));
    assert!(open_uses_sandbox_owner(true, PrepareResources));
    assert!(!open_uses_sandbox_owner(true, Stop));
    assert_eq!(open_owner_router(false, Some(7)), Some(7));
    assert_eq!(open_owner_router(true, Some(7)), None);
    assert!(matches!(
        open_owner_route(Some(7), false),
        OpenOwnerRoute::Sandbox(7)
    ));
    assert!(matches!(
        open_owner_route(Some(7), true),
        OpenOwnerRoute::Refuse
    ));
    assert!(matches!(
        open_owner_route(None::<u64>, true),
        OpenOwnerRoute::Unscoped
    ));
    assert_eq!(
        open_agent_receiver(Some("agent"), Some("agent"), true),
        AgentReceiverRoute::Lease
    );
    assert_eq!(
        open_agent_receiver(Some("agent"), Some("other"), true),
        AgentReceiverRoute::Refuse
    );
    assert_eq!(
        open_agent_receiver(None, None, false),
        AgentReceiverRoute::Unscoped
    );
    assert_eq!(
        open_agent_receiver(None, None, true),
        AgentReceiverRoute::Refuse
    );
    assert_eq!(
        open_native_lane(Some(PurgeSlot("agent")), true, true),
        (NativeHttpLane::CloseAgent, RuntimeWorkloadClass::Control)
    );
    assert_eq!(
        open_native_lane(Some(Stop), true, false),
        (NativeHttpLane::Control, RuntimeWorkloadClass::Control)
    );
    assert_eq!(
        open_native_lane(Some(Restart), false, false),
        (NativeHttpLane::Control, RuntimeWorkloadClass::Continuity)
    );
    assert_eq!(
        open_native_lane(Some(OpenComplete), false, false),
        (NativeHttpLane::Control, RuntimeWorkloadClass::Ordinary)
    );
    assert_eq!(
        open_native_lane(None, true, true),
        (NativeHttpLane::Ownership, RuntimeWorkloadClass::Control)
    );
    assert_eq!(open_response_limit(true), 384 * 1024 * 1024);
    assert_eq!(open_response_limit(false), 32 * 1024);
    use DirectReceiverCheck::*;
    assert_eq!(open_direct_receiver_check(false, None, None), Refuse);
    assert_eq!(open_direct_receiver_check(true, None, None), CheckAddress);
    assert_eq!(open_direct_receiver_check(true, Some(false), None), Refuse);
    assert_eq!(
        open_direct_receiver_check(true, Some(true), None),
        CheckToken
    );
    assert_eq!(
        open_direct_receiver_check(true, Some(true), Some(false)),
        Refuse
    );
    assert_eq!(
        open_direct_receiver_check(true, Some(true), Some(true)),
        Accept
    );
    assert!(open_close_lane_probe(Some(Stop), true));
    assert!(open_close_lane_probe(Some(PurgeSlot("agent")), true));
    assert!(!open_close_lane_probe(Some(Stop), false));
    assert!(!open_close_lane_probe(Some(Restart), true));
}

#[test]
fn actual_open_input_rejects_invalid_provenance_before_operation_id() {
    use cma_runtime_wire::{
        wire::v4::{
            MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotRequest, RuntimeIdentity,
        },
        AgentSlot,
    };
    use cma_sandbox_adapter::{
        hosted_control_values::HostedMutation,
        hosted_provider_open::{validate_mutation_input, OpenRequestRefusal},
    };

    let provenance = MutationProvenance {
        originating_fence: 7,
        runtime: RuntimeIdentity {
            sandbox_id: "sandbox".into(),
            generation: 2,
            home_identity: "home".into(),
            boot_id: "b".repeat(32),
        },
        workspace_id: None,
    };
    let payload = |operation: &str| PurgeAgentSlotPayload {
        rt_op_id: operation.into(),
        slot: AgentSlot::new("agent"),
        worktree: None,
    };
    let missing = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new(7, payload("bad")));
    assert_eq!(
        validate_mutation_input(&missing),
        Err(OpenRequestRefusal::Provenance)
    );
    let invalid = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new_v4(
        6,
        payload("bad"),
        provenance.clone(),
    ));
    assert_eq!(
        validate_mutation_input(&invalid),
        Err(OpenRequestRefusal::Provenance)
    );
    let bad = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new_v4(
        7,
        payload("bad"),
        provenance.clone(),
    ));
    assert_eq!(
        validate_mutation_input(&bad),
        Err(OpenRequestRefusal::OperationId)
    );
    let operation = "a".repeat(64);
    let good = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new_v4(
        8,
        payload(&operation),
        provenance.clone(),
    ));
    assert_eq!(
        validate_mutation_input(&good),
        Ok((8, operation.as_str(), &provenance))
    );
}

#[test]
fn actual_open_reply_preserves_guarded_receipt_and_refusals() {
    use cma_runtime_wire::{
        wire::{
            v4::{
                ControlResponse, MutationRefusal, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
                PurgeAgentSlotRequest, Reopened, RestartAgentReceipt, StopAgentPayload,
                StopAgentReceipt, StopAgentRequest,
            },
            FencedReceipt,
        },
        AgentSlot, ConversationId,
    };
    use cma_sandbox_adapter::{
        hosted_control_values::{HostedMutation, HostedMutationReceipt},
        hosted_provider_open::{decode_guarded_open_reply, OpenReplyRefusal},
    };
    use http::StatusCode;

    let operation = "c".repeat(64);
    let slot = AgentSlot::new("agent");
    let purge = HostedMutation::PurgeSlot(PurgeAgentSlotRequest::new(
        7,
        PurgeAgentSlotPayload {
            rt_op_id: operation.clone(),
            slot: slot.clone(),
            worktree: None,
        },
    ));
    let expected = HostedMutationReceipt::PurgeSlot(FencedReceipt::new(
        7,
        PurgeAgentSlotReceipt {
            rt_op_id: operation.clone(),
            slot: slot.clone(),
        },
    ));
    let HostedMutationReceipt::PurgeSlot(receipt) = &expected else {
        unreachable!()
    };
    let bytes = serde_json::to_vec(receipt).unwrap();
    let good = decode_guarded_open_reply(&purge, StatusCode::OK, &bytes, None, None, |received| {
        assert_eq!(received, &expected);
        Ok::<_, ()>(())
    });
    assert!(matches!(good, Ok(received) if received == expected));
    let correlation = decode_guarded_open_reply(&purge, StatusCode::OK, &bytes, None, None, |_| {
        Err("foreign")
    });
    assert!(matches!(
        correlation,
        Err(OpenReplyRefusal::Correlation("foreign"))
    ));
    let stale = serde_json::to_vec(&MutationRefusal::StaleFence { current_fence: 8 }).unwrap();
    let newer = decode_guarded_open_reply(
        &purge,
        StatusCode::CONFLICT,
        &stale,
        None,
        None,
        |_| -> Result<(), ()> { panic!("stale must not validate payload") },
    );
    assert!(matches!(newer, Err(OpenReplyRefusal::StaleFence(8))));
    let stop = HostedMutation::Stop(StopAgentRequest::new(
        7,
        StopAgentPayload {
            rt_op_id: operation.clone(),
            slot: slot.clone(),
        },
    ));
    let mismatched = serde_json::to_vec(&ControlResponse::RestartAgent(FencedReceipt::new(
        7,
        RestartAgentReceipt {
            rt_op_id: operation.clone(),
            reopened: Reopened {
                agent_id: slot.clone(),
                conversation_id: ConversationId::new("conversation"),
            },
        },
    )))
    .unwrap();
    let wrong = decode_guarded_open_reply(
        &stop,
        StatusCode::OK,
        &mismatched,
        None,
        None,
        |_| -> Result<(), ()> { panic!("wrong tag must not validate payload") },
    );
    assert!(matches!(wrong, Err(OpenReplyRefusal::WrongOperation)));
    let stop_receipt = FencedReceipt::new(
        7,
        StopAgentReceipt {
            rt_op_id: operation,
            slot,
            live_processes: 0,
        },
    );
    let tagged = serde_json::to_vec(&ControlResponse::StopAgent(stop_receipt.clone())).unwrap();
    let result = decode_guarded_open_reply(&stop, StatusCode::OK, &tagged, None, None, |_| {
        Ok::<_, ()>(())
    });
    assert!(matches!(result, Ok(HostedMutationReceipt::Stop(receipt)) if receipt == stop_receipt));
}
