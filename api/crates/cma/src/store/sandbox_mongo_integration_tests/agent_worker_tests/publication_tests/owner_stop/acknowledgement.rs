use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::bson::doc;

pub(super) async fn seed_stop_acknowledgement(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    at: &str,
) {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use layer2_core::sandbox::store::{AgentRuntimeLineage, AgentStopReceipt};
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
    let lineage = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: binding.provision_generation.unwrap(),
        home_identity: home.identity().unwrap(),
        boot_id: binding.boot_id.clone().unwrap(),
    };
    let receipt = DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: lineage.sandbox_id.to_string(),
                generation: lineage.generation,
                home_identity: lineage.home_identity.clone(),
                boot_id: lineage.boot_id.clone(),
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
    };
    let stop = AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: agent.workspace_id.clone(),
        runtime: lineage,
        operation_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        completed_at: at.into(),
    };
    assert_eq!(
        store
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                doc! {"$set": {"owner_stop_acknowledgement": {
                    "stop": mongodb::bson::serialize_to_bson(&stop).unwrap(),
                    "worktree_id": agent.worktree_id.as_str(),
                    "conversation_id": agent.conversation.conversation_id.as_ref().unwrap(),
                    "receipt": mongodb::bson::serialize_to_bson(&receipt).unwrap(),
                }}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
}
