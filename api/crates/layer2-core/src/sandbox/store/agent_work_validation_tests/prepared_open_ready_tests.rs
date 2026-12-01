use super::*;
use crate::sandbox::agent_work::OriginalOpenReceipt;
use crate::sandbox::store::{validate_prepared_agent_open_ready, AgentStartupReady};

pub(super) fn ready() -> (Agent, Worktree, AgentWorkMutation, AgentStartupReady) {
    let (mut current, tree) = claimed_operation(
        MajorOpKind::StartAgent,
        AgentStatus::Starting,
        WorktreeStatus::Creating,
    );
    current.origin = AgentOrigin::Lifecycle {
        operation_id: "prepared-operation".into(),
    };
    current.work.warm_conversation_id = Some("prepared-conversation".into());
    current.work.resolved_skills = Some(vec![]);
    current.profile.content.system_prompt.clear();

    let lease = current.operation_lease().unwrap();
    let effect_key = lease
        .effect_keys(current.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    let proof = AgentStartupReady {
        agent_id: current.id.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", tree.name),
        effect_key,
        open_request_sha256: "a".repeat(64),
        authority_fence: lease.op_fence,
        runtime_generation: 1,
        conversation_id: "prepared-conversation".into(),
        worktree_path: tree.path.clone(),
        worktree_base_commit: tree.base_commit.clone(),
    };
    let mut next = current.clone();
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.work.original_open = Some(
        OriginalOpenReceipt::from_startup(
            lease.op_id.clone(),
            lease.originating_fence(),
            &proof,
            AT.into(),
        )
        .unwrap(),
    );
    next.work.settle(AT.into());
    next.transition(AgentStatus::Ready, AT.into(), None)
        .unwrap();
    next.conversation.last_seq += 2;
    let mut ready_tree = tree.clone();
    ready_tree.branch.clone_from(&proof.worktree_branch);
    ready_tree.transition(WorktreeStatus::Ready).unwrap();
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree: Some(versioned(&tree, ready_tree)),
        appended_at: AT.into(),
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }),
        agent_logs: vec![
            AgentLogKind::ConversationOpened {
                conversation_id: proof.conversation_id.clone(),
                runtime_generation: 1,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ],
    };
    (current, tree, mutation, proof)
}

pub(super) fn validate(
    current: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
    proof: &AgentStartupReady,
) -> Result<(), SandboxStoreError> {
    validate_prepared_agent_open_ready(
        current,
        tree,
        current.conversation.last_seq,
        mutation,
        proof,
    )
}

#[test]
fn prepared_open_ready_requires_exact_startup_custody_and_independent_open_proof() {
    let (current, tree, mutation, proof) = ready();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    assert_conflict(&current, &tree, &mutation);
    for case in [
        "digest",
        "missing receipt",
        "conversation",
        "generation",
        "missing log",
        "missing event",
        "missing worktree",
        "agent revision",
        "fence",
        "expired lease",
        "origin",
        "missing prepared conversation",
        "worktree revision",
        "active successor",
        "extra log",
        "ready timestamp",
        "proof fence",
        "effect key",
        "proof conversation",
        "proof generation",
        "worktree path",
        "worktree branch",
        "worktree base commit",
    ] {
        let (mut current, mut tree, mut mutation, mut proof) = ready();
        match case {
            "digest" => proof.open_request_sha256 = "b".repeat(64),
            "missing receipt" => mutation.agent.work.original_open = None,
            "conversation" => mutation.agent.conversation.conversation_id = Some("foreign".into()),
            "generation" => mutation.agent.conversation.runtime_generation = Some(2),
            "missing log" => {
                mutation.agent_logs.remove(0);
                mutation.agent.conversation.last_seq -= 1;
            }
            "missing event" => mutation.sandbox_event = None,
            "missing worktree" => mutation.worktree = None,
            "agent revision" => mutation.agent.revision += 1,
            "fence" => mutation.fence += 1,
            "expired lease" => {
                let mut lease = current.operation_lease().unwrap().clone();
                lease.lease_until_ms =
                    i64::try_from(crate::seconds_from_rfc3339(AT).unwrap()).unwrap() * 1_000;
                current.hydrate_operation_lease(Some(lease));
            }
            "origin" => {
                current.origin = AgentOrigin::Manual;
                mutation.agent.origin = current.origin.clone();
            }
            "missing prepared conversation" => current.work.warm_conversation_id = None,
            "worktree revision" => tree.revision += 1,
            "active successor" => mutation
                .agent
                .hydrate_operation_lease(current.operation_lease().cloned()),
            "extra log" => mutation.agent_logs.push(AgentLogKind::Deleted),
            "ready timestamp" => mutation.agent.ready_at = Some(NOW.into()),
            "proof fence" => proof.authority_fence += 1,
            "effect key" => proof.effect_key = "unrelated-open".into(),
            "proof conversation" => proof.conversation_id = "foreign".into(),
            "proof generation" => proof.runtime_generation += 1,
            "worktree path" => proof.worktree_path.push_str("-wrong"),
            "worktree branch" => proof.worktree_branch.push_str("-wrong"),
            "worktree base commit" => proof.worktree_base_commit = "b".repeat(40),
            _ => unreachable!(),
        }
        assert_eq!(
            validate(&current, &tree, &mutation, &proof),
            Err(SandboxStoreError::Conflict),
            "{case}"
        );
    }
}

#[test]
fn prepared_open_ready_preserves_recorded_instructions() {
    let (mut current, tree, mut mutation, proof) = ready();
    current.profile.content.system_prompt = "Recorded environment instructions".into();
    current.profile.digest = crate::profiles::content_digest(&current.profile.content).unwrap();
    mutation.agent.profile = current.profile.clone();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    mutation
        .agent
        .profile
        .content
        .system_prompt
        .push_str(" changed");
    assert_eq!(
        validate(&current, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
}
