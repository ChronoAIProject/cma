use super::{AgentWorkMutation, SandboxMutationGuard, SandboxStoreError};
use crate::sandbox::{
    Agent, AgentSkillInstallStatus, AgentSkillInstallation, AgentStatus, AgentWorkLease, Sandbox,
    SandboxHome, SandboxStatus, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
};
use crate::AgentId;

/// Transient authority captured before obtaining a skill result. Stores must
/// validate it and write the parents in the publication's own transaction.
#[derive(Debug, Clone)]
pub struct AgentSkillResultGuard {
    agent_id: AgentId,
    installation: AgentSkillInstallation,
    lease: AgentWorkLease,
    conversation_generation: Option<u64>,
    sandbox: SandboxMutationGuard,
    home: Option<Box<SandboxHome>>,
    workspace: Workspace,
    worktree: Worktree,
}

impl AgentSkillResultGuard {
    /// Accept the stored branch for either a historical or an atomic Agent open.
    /// The open publication checks the exact effect key when it first binds the branch.
    pub fn matches_worktree_branch(name: &str, branch: &str) -> bool {
        let legacy = format!("cma/{name}");
        if branch == legacy {
            return true;
        }
        branch
            .strip_prefix(&legacy)
            .and_then(|suffix| suffix.strip_prefix('-'))
            .is_some_and(|operation| {
                operation.len() == 64
                    && operation
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
    }

    pub fn capture(
        agent: &Agent,
        sandbox: &Sandbox,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<Self, SandboxStoreError> {
        eligible(agent, sandbox, workspace, worktree)?;
        let installation = agent
            .work
            .pending_skill()
            .ok_or(SandboxStoreError::Conflict)?;
        let lease = agent
            .work
            .lease
            .as_ref()
            .filter(|lease| {
                installation.origin.as_ref().is_some_and(|origin| {
                    !origin.operation_id.is_empty()
                        && (1..=lease.fence).contains(&origin.originating_fence)
                })
            })
            .ok_or(SandboxStoreError::Conflict)?;
        Ok(Self {
            agent_id: agent.id.clone(),
            installation: installation.clone(),
            lease: lease.clone(),
            conversation_generation: agent.conversation.runtime_generation,
            sandbox: SandboxMutationGuard::capture(sandbox),
            home: sandbox.lifecycle.home.clone(),
            workspace: workspace.clone(),
            worktree: worktree.clone(),
        })
    }

    pub fn validate(
        &self,
        current: &Agent,
        sandbox: &Sandbox,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<(), SandboxStoreError> {
        eligible(current, sandbox, workspace, worktree)?;
        if current.id != self.agent_id
            || current.work.pending_skill() != Some(&self.installation)
            || current.work.lease.as_ref() != Some(&self.lease)
            || current.conversation.runtime_generation != self.conversation_generation
            || sandbox.revision < self.sandbox.expected_revision
            || workspace.revision < self.workspace.revision
            || workspace.next_worktree_number < self.workspace.next_worktree_number
            || worktree.revision < self.worktree.revision
            || sandbox.lifecycle.home != self.home
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut original = self.sandbox.clone();
        original.expected_revision = sandbox.revision;
        let mut workspace = workspace.clone();
        workspace.revision = self.workspace.revision;
        workspace.next_worktree_number = self.workspace.next_worktree_number;
        let mut worktree = worktree.clone();
        worktree.revision = self.worktree.revision;
        if !original.matches(sandbox) || workspace != self.workspace || worktree != self.worktree {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

/// Stop/Delete and log-capacity cleanup have separate validation. This boundary
/// covers the ordinary result of the pending skill operation only.
pub fn requires_agent_skill_result_guard(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    current.status == AgentStatus::Ready
        && current.work.pending_skill().is_some()
        && mutation.agent.status == AgentStatus::Ready
        && mutation.agent.work.live_skills.last().is_some_and(|skill| {
            matches!(
                skill.status,
                AgentSkillInstallStatus::Installed | AgentSkillInstallStatus::Failed
            )
        })
}

fn eligible(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<(), SandboxStoreError> {
    let valid = agent.status == AgentStatus::Ready
        && agent.requested_stop_reason.is_none()
        && agent.deleted_at.is_none()
        && agent.operation_lease().is_none()
        && sandbox.id == agent.sandbox_id
        && sandbox.owner == agent.owner
        && (sandbox.status == SandboxStatus::Active || sandbox.restored_connection_is_ready(agent))
        && sandbox.lifecycle.checkpoint_capture.is_none()
        && sandbox.credential.delivered
        // A numbered parent requires conversation lineage. The guard captures
        // the parent binding and the Agent's conversation generation separately.
        && sandbox
            .runtime
            .as_ref()
            .is_some_and(|runtime| match runtime.provision_generation {
                None => true,
                Some(generation) => {
                    generation > 0
                        && agent
                            .conversation
                            .runtime_generation
                            .is_some_and(|generation| generation > 0)
                }
            })
        && workspace.id == agent.workspace_id
        && workspace.sandbox_id == sandbox.id
        && workspace.owner == agent.owner
        && workspace.status == WorkspaceStatus::Ready
        && worktree.id == agent.worktree_id
        && worktree.workspace_id == workspace.id
        && worktree.sandbox_id == sandbox.id
        && worktree.owner == agent.owner
        && worktree.status == WorktreeStatus::Ready
        && worktree.agent_id.as_ref() == Some(&agent.id)
        && worktree.path == format!("{}/.worktrees/{}", workspace.path, worktree.name)
        && AgentSkillResultGuard::matches_worktree_branch(&worktree.name, &worktree.branch)
        && workspace.resolved_commit.as_ref() == Some(&worktree.base_commit);
    if valid {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

#[cfg(test)]
mod tests {
    use super::AgentSkillResultGuard;
    use crate::operation_keys::DeterministicKeyTree;
    use crate::sandbox::agent_live_skills::AgentSkillAdmissionOrigin;
    use crate::sandbox::tests::{agent, sandbox, workspace, worktree};
    use crate::sandbox::{
        Agent, AgentSkillInstallation, AgentStatus, AgentWorkLease, RuntimeBinding, Sandbox,
        Workspace, Worktree,
    };

    fn skill_result_fixture() -> (Agent, Sandbox, Workspace, Worktree) {
        let mut agent = agent();
        agent.status = AgentStatus::Ready;
        agent.conversation.runtime_generation = Some(1);
        let mut installation = AgentSkillInstallation::new(
            serde_json::from_value(serde_json::json!({
                "source": "ornn",
                "id": "skill-fixture",
                "version": "1"
            }))
            .unwrap(),
        );
        installation.origin = Some(AgentSkillAdmissionOrigin {
            operation_id: "install-skill:1".into(),
            originating_fence: 1,
        });
        agent.work.live_skills.push(installation);
        agent.work.lease = Some(AgentWorkLease {
            holder: "skill-worker".into(),
            fence: 2,
            expires_at: "2030-01-01T00:00:00Z".into(),
        });
        let mut sandbox = sandbox();
        sandbox.runtime = Some(RuntimeBinding {
            boot_id: Some("boot-fixture".into()),
            runtime_id: "runtime-fixture".into(),
            runtime_version: "test".into(),
            provision_generation: Some(2),
            bound_at: sandbox.created_at.clone(),
        });
        let workspace = workspace();
        let mut worktree = worktree();
        worktree.base_commit = workspace.resolved_commit.clone().unwrap();
        (agent, sandbox, workspace, worktree)
    }

    #[test]
    fn skill_result_accepts_a_historical_or_atomic_worktree_branch() {
        let (agent, sandbox, workspace, mut worktree) = skill_result_fixture();
        let historical =
            AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree).unwrap();
        let key = DeterministicKeyTree::new(agent.id.as_str(), "open-fixture", 1)
            .supervisor_operation_key("open_agent_complete");
        worktree.branch = format!("cma/wt-1-{key}");
        let atomic =
            AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree).unwrap();
        assert!(atomic
            .validate(&agent, &sandbox, &workspace, &worktree)
            .is_ok());
        assert!(historical
            .validate(&agent, &sandbox, &workspace, &worktree)
            .is_err());

        let mut successor = agent.clone();
        successor.work.lease.as_mut().unwrap().fence += 1;
        assert!(atomic
            .validate(&successor, &sandbox, &workspace, &worktree)
            .is_err());
        successor.work.lease.clone_from(&agent.work.lease);
        successor.work.live_skills[0]
            .origin
            .as_mut()
            .unwrap()
            .originating_fence += 1;
        assert!(atomic
            .validate(&successor, &sandbox, &workspace, &worktree)
            .is_err());

        for branch in [
            format!("cma/wt-10-{key}"),
            format!("cma/wt-1-{}", &key.as_str()[..63]),
            format!("cma/wt-1-{}g", &key.as_str()[..63]),
            format!("cma/wt-1-{}", key.as_str().to_ascii_uppercase()),
            format!("cma/wt-1-{key}/nested"),
        ] {
            worktree.branch = branch;
            assert!(
                AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree).is_err()
            );
        }
    }

    #[test]
    fn skill_result_fences_each_numbered_generation() {
        let (mut agent, mut sandbox, workspace, worktree) = skill_result_fixture();
        let guard = AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree)
            .expect("conversation generation 1 and provision generation 2 are independent");
        guard
            .validate(&agent, &sandbox, &workspace, &worktree)
            .unwrap();

        for (conversation, provision) in [(Some(0), 2), (Some(1), 0), (None, 2)] {
            agent.conversation.runtime_generation = conversation;
            sandbox.runtime.as_mut().unwrap().provision_generation = Some(provision);
            assert!(
                AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree).is_err(),
                "captured conversation generation {conversation:?}, provision generation {provision}"
            );
            assert!(guard
                .validate(&agent, &sandbox, &workspace, &worktree)
                .is_err());
        }

        for (conversation, provision) in [(2, 2), (1, 3)] {
            agent.conversation.runtime_generation = Some(conversation);
            sandbox.runtime.as_mut().unwrap().provision_generation = Some(provision);
            assert!(guard
                .validate(&agent, &sandbox, &workspace, &worktree)
                .is_err());
        }
    }

    #[test]
    fn skill_result_accepts_a_historical_unnumbered_runtime() {
        let (mut agent, mut sandbox, workspace, worktree) = skill_result_fixture();
        agent.conversation.runtime_generation = None;
        sandbox.runtime.as_mut().unwrap().provision_generation = None;
        AgentSkillResultGuard::capture(&agent, &sandbox, &workspace, &worktree)
            .unwrap()
            .validate(&agent, &sandbox, &workspace, &worktree)
            .unwrap();
    }
}
