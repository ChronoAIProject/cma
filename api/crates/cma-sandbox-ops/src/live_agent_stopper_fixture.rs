use cma_sandbox_ops::live_agent_stopper::DurableAgentControlReceipt;
use layer3_adapter::wire::v4::MutationProvenance;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
    RuntimeIdentity, StopAgentPayload, StopAgentReceipt,
};
use layer3_adapter::wire::{FencedReceipt, FencedRequest};
use layer3_adapter::AdapterError;
use layer3_adapter::{AgentSlot, ConversationId};

#[test]
fn durable_control_receipt_preserves_original_provenance() {
    let receipt = DurableAgentControlReceipt::Stop {
        provenance: provenance(),
        response: FencedReceipt::new(
            7,
            StopAgentReceipt {
                rt_op_id: "derived-stop".into(),
                slot: AgentSlot("agent".into()),
                live_processes: 0,
            },
        ),
    };
    let bson = mongodb::bson::serialize_to_document(&receipt).unwrap();
    assert_eq!(
        mongodb::bson::deserialize_from_document::<DurableAgentControlReceipt>(bson).unwrap(),
        receipt
    );
}

fn provenance() -> MutationProvenance {
    MutationProvenance {
        originating_fence: 5,
        runtime: RuntimeIdentity {
            sandbox_id: "sandbox".into(),
            generation: 2,
            home_identity: "home".into(),
            boot_id: "boot".into(),
        },
        workspace_id: Some("workspace".into()),
    }
}

#[test]
fn durable_stop_receipt_requires_current_fence_and_empty_exact_slot() {
    let slot = AgentSlot("agent".into());
    let mut request = FencedRequest::new_v4(
        7,
        StopAgentPayload {
            rt_op_id: "derived-stop".into(),
            slot: slot.clone(),
        },
        provenance(),
    );
    let mut response = FencedReceipt::new(
        7,
        StopAgentReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            slot,
            live_processes: 0,
        },
    );
    assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_ok());

    response.authority_fence = 6;
    assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
    response.authority_fence = 7;
    response.receipt.live_processes = 1;
    assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
    response.receipt.live_processes = 0;
    response.receipt.slot = AgentSlot("other-agent".into());
    assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
    response.receipt.slot = request.request.slot.clone();
    request.provenance = None;
    assert!(DurableAgentControlReceipt::stop(&request, response).is_err());
}

#[test]
fn durable_restart_receipt_requires_the_original_operation_and_conversation() {
    let mut request = FencedRequest::new_v4(
        7,
        RestartAgentPayload {
            rt_op_id: "derived-restart".into(),
            agent: ReopenAgent {
                agent_id: AgentSlot("agent".into()),
                conversation_id: ConversationId::new("retained"),
                cwd: "/work".into(),
                home: "/home".into(),
                launch: AgentProcessPlan {
                    program: "synthetic".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        },
        provenance(),
    );
    let mut response = FencedReceipt::new(
        7,
        RestartAgentReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            reopened: Reopened {
                agent_id: request.request.agent.agent_id.clone(),
                conversation_id: request.request.agent.conversation_id.clone(),
            },
        },
    );
    assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_ok());

    response.receipt.rt_op_id = "other-restart".into();
    assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_err());
    response
        .receipt
        .rt_op_id
        .clone_from(&request.request.rt_op_id);
    response.receipt.reopened.conversation_id = ConversationId::new("different");
    assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_err());
    request.request.agent.conversation_id = ConversationId::new("");
    response.receipt.reopened.conversation_id = ConversationId::new("");
    assert!(DurableAgentControlReceipt::restart(&request, response).is_err());
}

#[test]
fn receipt_refusal_order_pins_operation_before_provenance_before_slot() {
    let mut request = FencedRequest::new_v4(
        7,
        StopAgentPayload {
            rt_op_id: "derived-stop".into(),
            slot: AgentSlot("agent".into()),
        },
        provenance(),
    );
    request.provenance.as_mut().unwrap().originating_fence = 8;
    let mut response = FencedReceipt::new(
        6,
        StopAgentReceipt {
            rt_op_id: "other-op".into(),
            slot: AgentSlot("wrong-agent".into()),
            live_processes: 1,
        },
    );
    assert!(
        matches!(DurableAgentControlReceipt::stop(&request, response.clone()),
        Err(AdapterError::Rejected(message)) if message == "Agent control receipt did not match the admitted operation and fence")
    );
    response.authority_fence = 7;
    response.receipt.rt_op_id = "derived-stop".into();
    assert!(
        matches!(DurableAgentControlReceipt::stop(&request, response.clone()),
        Err(AdapterError::Rejected(message)) if message == "Agent control receipt requires exact receiver provenance")
    );
    request.provenance.as_mut().unwrap().originating_fence = 7;
    assert!(
        matches!(DurableAgentControlReceipt::stop(&request, response),
        Err(AdapterError::Rejected(message)) if message == "Stop receipt did not prove the admitted slot is empty")
    );
}
