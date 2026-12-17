use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{Agent, Sandbox};

pub(super) fn stop_acknowledgement(
    agent: &Agent,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
) -> DurableAgentControlReceipt {
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::AgentSlot;

    let binding = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation: binding.provision_generation.unwrap(),
                home_identity: home.identity().unwrap(),
                boot_id: binding.boot_id.clone().unwrap(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    }
}
