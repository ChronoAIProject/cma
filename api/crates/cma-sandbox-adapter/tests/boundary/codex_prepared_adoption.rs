use std::{cell::Cell, future::ready};

use cma_runtime_wire::{
    runtime::{RuntimeCredential, DEFAULT_HOME_DIRECTORY},
    runtime_failure::WireValueError,
    wire::{v4, FencedReceipt, FencedRequest},
    AgentSlot,
};
use cma_sandbox_adapter::checked_prepared_adoption;

#[tokio::test]
async fn codex_prepared_adoption_boundaries() {
    let request: v4::PrepareAgentResourcesRequest = FencedRequest::new(
        7,
        v4::PrepareAgentResourcesPayload {
            rt_op_id: "c".repeat(64),
            credential: v4::CredentialPlan {
                value: RuntimeCredential::new("fixture-only"),
                custody_generation: None,
                github_route: None,
            },
            resources: v4::AgentResourcePlan {
                agent_id: AgentSlot::new("agent-7"),
                worktree: v4::WorktreeTarget { workspace: "repo".into(), name: "wt-7".into() },
                base: "d".repeat(40),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            conversation_id: "conversation-7".into(),
            launch: v4::AgentProcessPlan {
                program: "codex-acp".into(),
                args: vec![],
                env: Default::default(),
            },
        },
    );
    let receipt: v4::PrepareAgentResourcesResponse = FencedReceipt::new(
        7,
        v4::PrepareAgentResourcesReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            conversation_id: request.request.conversation_id.clone(),
            output_stream_id: uuid::Uuid::from_u128(7),
            resources: v4::PreparedAgentResources {
                agent_id: AgentSlot::new("agent-7"),
                home: "/home/cma/.cma/agents/agent-7/home".into(),
                worktree_path: "/home/cma/repo/.worktrees/wt-7".into(),
                branch: format!("cma/wt-7-{}", "a".repeat(64)),
                base_commit: "b".repeat(40),
            },
        },
    );
    assert_eq!(
        checked_prepared_adoption(&request, ready(Ok::<_, WireValueError>(receipt.clone())))
            .await
            .unwrap(),
        receipt,
    );

    let executed = Cell::new(0);
    let mut invalid = request.clone();
    invalid.request.resources.worktree.workspace = "repo/".into();
    let result = checked_prepared_adoption(&invalid, async {
        executed.set(executed.get() + 1);
        Ok::<_, WireValueError>(receipt.clone())
    })
    .await;
    assert_eq!(executed.get(), 0);
    assert!(matches!(result, Err(WireValueError::Rejected(detail)) if detail ==
        "prepared Agent adoption requires an exact operation and resource identity"));

    let error = WireValueError::Unavailable("provider fixture unavailable".into());
    let observed = checked_prepared_adoption(&request, ready(Err(error))).await;
    assert!(matches!(observed, Err(WireValueError::Unavailable(detail)) if detail ==
        "provider fixture unavailable"));

    let mut response = receipt;
    response.receipt.resources.base_commit = "b".repeat(64);
    assert!(
        checked_prepared_adoption(&request, ready(Ok::<_, WireValueError>(response.clone())))
            .await
            .is_ok()
    );
    response.receipt.resources.worktree_path = format!("{DEFAULT_HOME_DIRECTORY}/repo/.worktrees/wt-70");
    let observed = checked_prepared_adoption(&request, async {
        executed.set(executed.get() + 1);
        Ok::<_, WireValueError>(response)
    })
    .await;
    assert_eq!(executed.get(), 1);
    assert!(matches!(observed, Err(WireValueError::Rejected(detail)) if detail ==
        "runtime returned mismatched prepared Agent adoption evidence"));
}
