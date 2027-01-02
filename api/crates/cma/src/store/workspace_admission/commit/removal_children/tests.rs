use super::{parse_claimed_removal_children, ApplyError};
use crate::store::agents::agent_document;
use crate::store::sandbox_operator_mongo_integration_tests::{agent, sandbox, workspace};
use cma_core_store::worktrees::worktree_document;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentStatus, SandboxStatus, Worktree, WorktreeStatus};
use layer3_adapter::wire::v4::{PurgeAgentSlotReceipt, PurgeAgentSlotResponse};
use layer3_adapter::AgentSlot;
use mongodb::bson::{doc, serialize_to_document};

#[test]
fn claimed_victim_requires_the_exact_numbered_delete_receipt() {
    let parent = sandbox(
        "sbx_receipt",
        "owner",
        "receipt",
        SandboxStatus::Active,
        "v1",
    );
    let workspace = workspace(&parent);
    let agent = agent(&parent, "agt_receipt", AgentStatus::Deleted);
    let tree = worktree_document(&Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: agent.owner.clone(),
        name: "wt-receipt".into(),
        path: format!("{}/.worktrees/wt-receipt", workspace.path),
        branch: "cma/wt-receipt".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    })
    .unwrap();
    let lease = ActiveOpLease::successor(
        None,
        "delete-receipt".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    let receipt = |key: String| {
        serialize_to_document(&PurgeAgentSlotResponse::new(
            lease.op_fence,
            PurgeAgentSlotReceipt {
                rt_op_id: key,
                slot: AgentSlot::new(agent.id.as_str()),
            },
        ))
        .unwrap()
    };
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot")
        .to_string();
    let mut row = agent_document(&agent).unwrap();
    row.insert("op_lease", serialize_to_document(&lease).unwrap());
    row.insert(
        "agent_settled_operation",
        doc! {
            "operation_id": &lease.op_id,
            "op_fence": i64::try_from(lease.op_fence).unwrap(),
            "observation_generation": i64::try_from(agent.revision).unwrap(),
        },
    );
    row.insert("agent_delete_finality", receipt(key));
    let children =
        parse_claimed_removal_children(&workspace, vec![tree.clone()], vec![row.clone()])
            .unwrap_or_else(|_| panic!("the numbered receipt belongs to the original victim"));
    assert!(children.is_terminal());
    assert_eq!(
        children.identities(),
        doc! { "agents": [agent.id.as_str()], "worktrees": [agent.worktree_id.as_str()] }
    );

    row.insert("agent_delete_finality", receipt("another-operation".into()));
    assert!(matches!(
        parse_claimed_removal_children(&workspace, vec![tree], vec![row]),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}
