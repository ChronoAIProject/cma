use super::*;
use crate::operation_keys::DeterministicKeyTree;
use crate::sandbox::store::AgentStartupReady;

fn numbered() -> Fixture {
    let mut f = Fixture::new();
    let effect = DeterministicKeyTree::new(f.agent.id.as_str(), "start-agent", 4)
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    f.worktree.branch = format!("cma/{}-{effect}", f.worktree.name);
    let proof = AgentStartupReady {
        agent_id: f.agent.id.clone(),
        effect_key: effect,
        open_request_sha256: "b".repeat(64),
        authority_fence: 5,
        runtime_generation: 1,
        conversation_id: f.agent.conversation.conversation_id.clone().unwrap(),
        worktree_path: f.worktree.path.clone(),
        worktree_branch: f.worktree.branch.clone(),
        worktree_base_commit: f.worktree.base_commit.clone(),
    };
    f.agent.work.original_open = Some(
        OriginalOpenReceipt::from_startup("start-agent".into(), 4, &proof, NOW.into()).unwrap(),
    );
    f
}

#[test]
fn recovery_accepts_only_the_exact_numbered_branch_and_original_worktree() {
    let f = numbered();
    assert_eq!(f.classify(), CapacityRecoveryDisposition::EvidenceRequired);
    assert!(f.worktree.validate_prerequisites(&f.workspace).is_err());
    for case in 0..7 {
        let mut changed = f.clone();
        match case {
            0 => changed.worktree.branch.push('a'),
            1 => changed.worktree.branch = format!("cma/wt-1-{}", "a".repeat(64)),
            2 => changed.worktree.path.push('x'),
            3 => changed.worktree.base_commit = "b".repeat(40),
            4 => changed.agent.work.original_open = None,
            5 => changed.agent.conversation.conversation_id = Some("other".into()),
            _ => {
                let receipt = changed.agent.work.original_open.as_mut().unwrap();
                receipt.operation_id = "b".repeat(64);
                changed.worktree.branch = format!("cma/wt-1-{}", receipt.operation_id);
            }
        }
        assert_eq!(
            changed.classify(),
            CapacityRecoveryDisposition::InvalidState,
            "case {case}"
        );
    }
}
