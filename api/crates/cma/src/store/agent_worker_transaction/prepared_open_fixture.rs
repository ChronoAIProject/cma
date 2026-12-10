use layer2_core::sandbox::agent_capacity_recovery::state::OriginalOpenReceipt;
use layer2_core::sandbox::store::{AgentStartupReady, AgentWorkMutation, VersionedWorktree};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, SandboxEventKind, Worktree, WorktreeStatus,
};

pub(crate) fn proof(agent: &Agent, tree: &Worktree) -> AgentStartupReady {
    let lease = agent.operation_lease().expect("fixture StartAgent lease");
    let effect_key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    AgentStartupReady {
        agent_id: agent.id.clone(),
        authority_fence: lease.op_fence,
        conversation_id: agent
            .work
            .warm_conversation_id
            .clone()
            .expect("fixture warm conversation"),
        runtime_generation: 1,
        worktree_path: tree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", tree.name),
        worktree_base_commit: tree.base_commit.clone(),
        open_request_sha256: "a".repeat(64),
        effect_key,
    }
}

pub(crate) fn completion(agent: &Agent, tree: &Worktree) -> AgentWorkMutation {
    let at = "2026-09-05T00:00:00Z";
    let proof = proof(agent, tree);
    let lease = agent.operation_lease().unwrap();
    let mut next = agent.clone();
    next.work.cleanup_debt.clear();
    next.work.original_open = Some(
        OriginalOpenReceipt::from_startup(
            lease.op_id.clone(),
            lease.originating_fence(),
            &proof,
            at.to_owned(),
        )
        .unwrap(),
    );
    next.work.settle(at.to_owned());
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.conversation.last_seq += 2;
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .unwrap();
    let mut ready = tree.clone();
    ready.branch = proof.worktree_branch;
    ready.transition(WorktreeStatus::Ready).unwrap();
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree: Some(VersionedWorktree {
            worktree: ready,
            expected_revision: tree.revision,
        }),
        appended_at: at.to_owned(),
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }),
        agent_logs: vec![
            AgentLogKind::ConversationOpened {
                conversation_id: proof.conversation_id,
                runtime_generation: proof.runtime_generation,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ],
    }
}

impl crate::store::sandbox_mongo::MongoSandboxStore {
    pub(crate) fn prepared_open_test_publication(
        agent: &Agent,
        tree: &Worktree,
    ) -> (AgentWorkMutation, AgentStartupReady) {
        (completion(agent, tree), proof(agent, tree))
    }
}
