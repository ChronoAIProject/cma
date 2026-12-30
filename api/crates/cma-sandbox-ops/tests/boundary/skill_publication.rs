use std::time::{Duration, SystemTime};

use cma_sandbox_ops::agent_worker::{
    skill_publication::{current_skill_fence, same_skill_claim, SkillPublicationParents},
    skill_publication_rules::{
        has_required_skill_authority, matches_skill_authority, retries_skill_publication,
    },
};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{
    agent_live_skills::AgentSkillAdmissionOrigin, Agent, AgentSkillInstallation, AgentStatus,
    AgentWorkLease, ResolvedAgentSkill, Worktree, WorktreeStatus,
};

use super::{
    retained_agent_fixture::agent_fixture, runtime_authority_fixture,
    worker_custody::workspace_fixture,
};

#[test]
fn skill_parents_allow_bookkeeping_and_refuse_displacement() {
    let agent = agent_fixture();
    let (sandbox, _) = runtime_authority_fixture();
    let workspace = workspace_fixture(&sandbox);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: workspace.owner.clone(),
        name: "worktree-original".into(),
        path: "/home/cma/project/.worktrees/worktree-original".into(),
        branch: "agent/worktree-original".into(),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id),
        revision: 3,
    };
    let original = SkillPublicationParents {
        sandbox,
        workspace,
        worktree,
    };
    let mut progress = original.clone();
    progress.sandbox.revision += 2;
    progress.sandbox.updated_at = "2026-09-05T00:00:04Z".into();
    progress.sandbox.last_activity_at = "2026-09-05T00:00:04Z".into();
    progress.workspace.revision += 1;
    progress.workspace.next_worktree_number += 2;
    progress.worktree.revision += 1;
    assert!(original.compatible(&progress, true));
    assert!(!original.compatible(&progress, false));
    assert!(!progress.compatible(&original, true));

    progress.sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    assert!(!original.compatible(&progress, true));
}

#[test]
fn skill_claim_requires_the_current_holder_and_live_lease() {
    let mut agent = pending_agent();
    let deadline = lease_deadline();
    assert_eq!(
        current_skill_fence(&agent, "worker", deadline - Duration::from_millis(1)),
        Some(7)
    );
    assert_eq!(current_skill_fence(&agent, "worker", deadline), None);
    assert_eq!(
        current_skill_fence(&agent, "other", deadline - Duration::from_secs(1)),
        None
    );
    agent.status = AgentStatus::Working;
    assert_eq!(
        current_skill_fence(&agent, "worker", deadline - Duration::from_secs(1)),
        None
    );
}

#[test]
fn skill_result_requires_captured_intent_and_versioned_progress() {
    let original = pending_agent();
    let mut current = original.clone();
    let now = lease_deadline() - Duration::from_secs(1);
    assert!(same_skill_claim(&original, &current, "worker", now));
    current.conversation.last_seq += 1;
    assert!(!same_skill_claim(&original, &current, "worker", now));
    current.revision += 1;
    assert!(same_skill_claim(&original, &current, "worker", now));
    current.conversation.preferences.title = Some("Changed title".into());
    assert!(!same_skill_claim(&original, &current, "worker", now));
    current.conversation.preferences.revision += 1;
    assert!(same_skill_claim(&original, &current, "worker", now));
    current
        .work
        .live_skills
        .last_mut()
        .unwrap()
        .material
        .as_mut()
        .unwrap()
        .archive_sha256 = "b".repeat(64);
    assert!(!same_skill_claim(&original, &current, "worker", now));
}

#[test]
fn skill_dispatch_requires_the_original_live_authority() {
    assert!(has_required_skill_authority(false, false));
    assert!(has_required_skill_authority(true, true));
    assert!(!has_required_skill_authority(true, false));
    assert!(matches_skill_authority("agent-one", "agent-one"));
    assert!(!matches_skill_authority("agent-one", "agent-two"));
}

#[test]
fn only_the_bounded_skill_publication_attempts_are_retried() {
    assert!(retries_skill_publication(0, 8));
    assert!(retries_skill_publication(6, 8));
    assert!(!retries_skill_publication(7, 8));
    assert!(!retries_skill_publication(usize::MAX, 8));
}

fn pending_agent() -> Agent {
    let mut agent = agent_fixture();
    agent.status = AgentStatus::Ready;
    agent.work.lease = Some(AgentWorkLease {
        holder: "worker".into(),
        fence: 7,
        expires_at: "2026-09-05T00:00:30Z".into(),
    });
    let mut pending = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: layer2_core::SkillId("skill-original".into()),
        version: Some("1.2".into()),
    });
    pending.material = Some(ResolvedAgentSkill {
        source: pending.reference.source,
        id: pending.reference.id.clone(),
        name: None,
        version: "1.2".into(),
        archive_sha256: "a".repeat(64),
    });
    pending.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 4,
    });
    agent.work.live_skills.push(pending);
    agent
}

fn lease_deadline() -> SystemTime {
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:30Z").unwrap())
}
