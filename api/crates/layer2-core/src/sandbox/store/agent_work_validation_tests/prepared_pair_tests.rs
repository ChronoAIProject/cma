use super::prepared_open_ready_tests::{ready, validate};
use super::*;
use crate::sandbox::agent_work::OriginalOpenReceipt;

#[test]
fn prepared_replay_requires_the_pinned_home_and_resolved_empty_skills() {
    let (current, tree, mutation, proof) = ready();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    let mut unresolved = current.clone();
    unresolved.work.resolved_skills = None;
    assert_eq!(
        validate(&unresolved, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
    let mut foreign = current.clone();
    foreign.work.warm_conversation_id = Some("different-preparation".into());
    assert_eq!(
        validate(&foreign, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
    let mut manual = current;
    manual.origin = AgentOrigin::Manual;
    assert_eq!(
        validate(&manual, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn prepared_replay_preserves_the_exact_effect_through_custody_takeover() {
    let (mut current, tree, prior, mut proof) = ready();
    let incumbent = current.operation_lease().unwrap().clone();
    let takeover = incumbent
        .take_over(
            "replacement".into(),
            i64::try_from(crate::seconds_from_rfc3339(AT).unwrap()).unwrap() * 1_000 - 1,
        )
        .unwrap();
    assert_eq!(takeover.op_fence, incumbent.op_fence + 1);
    assert_eq!(takeover.originating_fence(), incumbent.originating_fence());
    assert_eq!(
        takeover
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str(),
        proof.effect_key
    );
    current.hydrate_operation_lease(Some(takeover.clone()));
    assert_eq!(
        validate(&current, &tree, &prior, &proof),
        Err(SandboxStoreError::Conflict)
    );

    let mut replay = prior;
    replay.holder.clone_from(&takeover.owner_member);
    replay.fence = takeover.op_fence;
    replay.agent.hydrate_operation_fence(takeover.op_fence);
    proof.authority_fence = takeover.op_fence;
    assert_eq!(validate(&current, &tree, &replay, &proof), Ok(()));
    assert_eq!(
        replay.agent.work.original_open,
        OriginalOpenReceipt::from_startup(
            takeover.op_id.clone(),
            takeover.originating_fence(),
            &proof,
            AT.into(),
        )
    );
    proof.authority_fence = incumbent.op_fence;
    assert_eq!(
        validate(&current, &tree, &replay, &proof),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn prepared_replay_cannot_publish_a_partial_or_unordered_result() {
    let (current, tree, mutation, proof) = ready();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    for case in [
        "duplicated-log",
        "reversed-logs",
        "worktree-only",
        "missing-digest",
        "changed-base",
        "rewritten-predecessor",
    ] {
        let mut forged = mutation.clone();
        let mut wrong_proof = proof.clone();
        match case {
            "duplicated-log" => forged.agent_logs.push(forged.agent_logs[0].clone()),
            "reversed-logs" => forged.agent_logs.reverse(),
            "worktree-only" => forged.agent.conversation.conversation_id = None,
            "missing-digest" => wrong_proof.open_request_sha256.clear(),
            "changed-base" => {
                forged.worktree.as_mut().unwrap().worktree.base_commit = "b".repeat(40)
            }
            "rewritten-predecessor" => forged.expected_agent_revision += 1,
            _ => unreachable!(),
        }
        assert_eq!(
            validate(&current, &tree, &forged, &wrong_proof),
            Err(SandboxStoreError::Conflict),
            "{case}"
        );
    }
    for status in [AgentStatus::Stopping, AgentStatus::Deleting] {
        let mut preempted = current.clone();
        preempted.status = status;
        assert_eq!(
            validate(&preempted, &tree, &mutation, &proof),
            Err(SandboxStoreError::Conflict)
        );
    }
}
