use super::super::adapter::checked_prepared_adoption;
use super::*;
use crate::wire::{FencedReceipt, FencedRequest};
use std::cell::Cell;

fn request() -> v4::PrepareAgentResourcesRequest {
    FencedRequest::new_v4(
        7,
        v4::PrepareAgentResourcesPayload {
            rt_op_id: "a".repeat(64),
            credential: v4::CredentialPlan {
                value: crate::RuntimeCredential::new("fixture-only"),
                custody_generation: Some(1),
                github_route: None,
            },
            resources: v4::AgentResourcePlan {
                agent_id: AgentSlot::new("agent-7"),
                worktree: v4::WorktreeTarget {
                    workspace: "repo".into(),
                    name: "wt-7".into(),
                },
                base: "a".repeat(40),
                files: Vec::new(),
                symlinks: Vec::new(),
                skills: Vec::new(),
            },
            conversation_id: "retained-conversation".into(),
            launch: v4::AgentProcessPlan {
                program: BRIDGE_PROGRAM.into(),
                args: Vec::new(),
                env: Default::default(),
            },
        },
        v4::MutationProvenance {
            originating_fence: 7,
            runtime: v4::RuntimeIdentity {
                sandbox_id: "sandbox-test".into(),
                generation: 3,
                home_identity: "a".repeat(43),
                boot_id: "b".repeat(32),
            },
            workspace_id: Some("workspace-test".into()),
        },
    )
}

fn received(request: &v4::PrepareAgentResourcesRequest) -> v4::PrepareAgentResourcesResponse {
    FencedReceipt::new(
        request.authority_fence,
        v4::PrepareAgentResourcesReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            conversation_id: request.request.conversation_id.clone(),
            resources: v4::PreparedAgentResources {
                worktree_path: "/home/cma/repo/.worktrees/wt-7".into(),
                branch: "cma/wt-7".into(),
                base_commit: "a".repeat(40),
                home: "/home/cma/.cma/agents/agent-7/home".into(),
                agent_id: AgentSlot::new("agent-7"),
            },
        },
    )
}

#[tokio::test]
async fn resource_batch_outer_adapter_validates_each_receipt_without_resending() {
    let request = request();
    let expected = received(&request);
    assert_eq!(
        checked_prepared_adoption(&request, async { Ok(expected.clone()) })
            .await
            .unwrap(),
        expected
    );
    let calls = Cell::new(0);
    for corrupt in 1..=8 {
        let mut reply = received(&request);
        match corrupt {
            1 => reply.authority_fence += 1,
            2 => reply.receipt.rt_op_id = "b".repeat(64),
            3 => reply.receipt.resources.worktree_path.push('x'),
            4 => reply.receipt.resources.branch.push('x'),
            5 => reply.receipt.resources.base_commit = "invalid".into(),
            6 => reply.receipt.resources.agent_id = AgentSlot::new("other"),
            7 => reply.receipt.resources.home.push('x'),
            8 => reply.receipt.conversation_id = "unexpected-conversation".into(),
            _ => unreachable!(),
        }
        let result = checked_prepared_adoption(&request, async {
            calls.set(calls.get() + 1);
            Ok(reply)
        })
        .await;
        assert!(result.is_err(), "corruption {corrupt}");
        assert_eq!(calls.get(), corrupt, "one request per call");
    }

    let stale = crate::AdapterError::StaleFence { current_fence: 8 };
    assert_eq!(
        checked_prepared_adoption(&request, async { Err(stale.clone()) }).await,
        Err(stale)
    );
}

#[tokio::test]
async fn resource_batch_invalid_identity_or_worktree_never_reaches_runtime() {
    let original = request();
    let calls = Cell::new(0);
    for invalid in 0..4 {
        let mut request = original.clone();
        match invalid {
            0 => request.authority_fence = 0,
            1 => request.request.rt_op_id = "invalid".into(),
            2 => request.request.resources.agent_id = AgentSlot::new("../other"),
            3 => request.request.resources.worktree.name = "../other".into(),
            _ => unreachable!(),
        }
        let result = checked_prepared_adoption(&request, async {
            calls.set(calls.get() + 1);
            Ok(received(&original))
        })
        .await;
        assert!(result.is_err());
    }
    assert_eq!(calls.get(), 0);
}
