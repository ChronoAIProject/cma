use cma_runtime::admission::{journal_replay, journal_subject, JournalKey};
use cma_runtime::mutation_subject::{same_ordinary_mutation_subject, MutationSubject};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Subject {
    AddWorktree {
        workspace: String,
        name: String,
        base: String,
    },
    RemoveWorktree {
        workspace: String,
        name: String,
    },
    InstallAgentSkill {
        request: cma_runtime_wire::agent_skill_install::AgentSkillInstallRequest,
    },
    CreateAgentHome {
        agent_id: String,
    },
    OpenAgent {
        agent_id: String,
        cwd: String,
        home: String,
    },
    CloseAgent {
        agent_id: String,
    },
    RemoveAgentHome {
        agent_id: String,
    },
}

impl Subject {
    // formal: no decision — Project each Serde variant to the matching borrowed subject tag and fields.
    pub(crate) fn observed(&self) -> MutationSubject<'_> {
        match self {
            Self::AddWorktree {
                workspace,
                name,
                base,
            } => MutationSubject::AddWorktree {
                workspace,
                name,
                base,
            },
            Self::RemoveWorktree { workspace, name } => {
                MutationSubject::RemoveWorktree { workspace, name }
            }
            Self::InstallAgentSkill { .. } => MutationSubject::InstallAgentSkill,
            Self::CreateAgentHome { agent_id } => {
                MutationSubject::CreateAgentHome { agent: agent_id }
            }
            Self::OpenAgent {
                agent_id,
                cwd,
                home,
            } => MutationSubject::OpenAgent {
                agent: agent_id,
                cwd,
                home,
            },
            Self::CloseAgent { agent_id } => MutationSubject::CloseAgent { agent: agent_id },
            Self::RemoveAgentHome { agent_id } => {
                MutationSubject::RemoveAgentHome { agent: agent_id }
            }
        }
    }
}

#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Operation {
    pub operation_id: String,
    pub request_sha256: String,
    pub payload_sha256: String,
    pub subject: Subject,
}

// formal: blocked — Borrow the Serde subject fields and observe the wire request digest calculation. | journal_subject_contract
fn skill(subject: &Subject) -> Option<(&[u8], bool)> {
    match subject {
        Subject::InstallAgentSkill { request } => Some((
            request.request_sha256.as_bytes(),
            request.has_valid_sha256(),
        )),
        _ => None,
    }
}

impl PartialEq for Operation {
    // formal: core — Project journal keys, ordinary subjects, and the checked wire digests of Skill requests. | mutation_subject::same_ordinary_mutation_subject
    fn eq(&self, other: &Self) -> bool {
        let same_fields = journal_replay(
            JournalKey::Mutation(
                self.operation_id.as_bytes(),
                self.request_sha256.as_bytes(),
                self.payload_sha256.as_bytes(),
            ),
            JournalKey::Mutation(
                other.operation_id.as_bytes(),
                other.request_sha256.as_bytes(),
                other.payload_sha256.as_bytes(),
            ),
            true,
        );
        if !same_fields {
            return false;
        }
        let disk = skill(&self.subject);
        let incoming = skill(&other.subject);
        journal_subject(
            same_ordinary_mutation_subject(self.subject.observed(), other.subject.observed()),
            disk,
            incoming,
        )
    }
}

#[cfg(test)]
#[test]
fn operation_equality_uses_the_observed_subject_fields() {
    let original = Operation {
        operation_id: "open".into(),
        request_sha256: "request".into(),
        payload_sha256: "payload".into(),
        subject: Subject::OpenAgent {
            agent_id: "agent-1".into(),
            cwd: "/workspace/one".into(),
            home: "/agents/one".into(),
        },
    };
    assert_eq!(original, original.clone());
    for (agent, cwd, home) in [
        ("agent-2", "/workspace/one", "/agents/one"),
        ("agent-1", "/workspace/two", "/agents/one"),
        ("agent-1", "/workspace/one", "/agents/two"),
    ] {
        let changed = Operation {
            subject: Subject::OpenAgent {
                agent_id: agent.into(),
                cwd: cwd.into(),
                home: home.into(),
            },
            ..original.clone()
        };
        assert_ne!(original, changed);
    }
    assert_ne!(
        original,
        Operation {
            subject: Subject::CloseAgent {
                agent_id: "agent-1".into(),
            },
            ..original.clone()
        }
    );
}

impl Operation {
    #[cfg(test)]
    pub(crate) fn install_agent_skill(
        request: &cma_runtime_wire::agent_skill_install::AgentSkillInstallRequest,
    ) -> Self {
        let mut request = request.clone();
        // The supervisor routes archives through its local proxy. Persist only
        // the path so a control-plane origin change cannot break durable replay.
        let mut skills = vec![&mut request.skill];
        if let Some(upgrade) = &mut request.upgrade {
            skills.push(&mut upgrade.previous);
        }
        for skill in skills {
            if let Ok(url) = url::Url::parse(&skill.source_url) {
                skill.source_url = url.path().to_owned();
                if let Some(query) = url.query() {
                    skill.source_url.push('?');
                    skill.source_url.push_str(query);
                }
            }
        }
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            payload_sha256: request.request_sha256.clone(),
            subject: Subject::InstallAgentSkill {
                request: request.clone(),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn add_worktree(request: &cma_runtime_wire::workspace::WorktreeRequest) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            payload_sha256: request.request_sha256.clone(),
            subject: Subject::AddWorktree {
                workspace: request.workspace.clone(),
                name: request.name.clone(),
                base: request.base.clone(),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn remove_worktree(request: &cma_runtime_wire::workspace::WorktreeRef) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            payload_sha256: request.request_sha256.clone(),
            subject: Subject::RemoveWorktree {
                workspace: request.workspace.clone(),
                name: request.name.clone(),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn create_agent_home(plan: &cma_runtime_wire::agent::AgentHomePlan) -> Self {
        Self {
            operation_id: plan.operation_id.clone(),
            request_sha256: plan.request_sha256.clone(),
            payload_sha256: plan.payload_sha256(),
            subject: Subject::CreateAgentHome {
                agent_id: plan.agent_id.as_str().into(),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn open_agent(launch: &cma_runtime_wire::agent::AgentLaunch) -> Self {
        Self {
            operation_id: launch.operation_id.clone(),
            request_sha256: launch.request_sha256.clone(),
            payload_sha256: launch.payload_sha256(),
            subject: Subject::OpenAgent {
                agent_id: launch.agent_id.as_str().into(),
                cwd: launch.cwd.clone(),
                home: launch.home.clone(),
            },
        }
    }

    pub(crate) fn close_agent(request: &cma_runtime_wire::agent::AgentCloseRequest) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            payload_sha256: request.request_sha256.clone(),
            subject: Subject::CloseAgent {
                agent_id: request.agent_id.as_str().into(),
            },
        }
    }

    pub(crate) fn remove_agent_home(
        request: &cma_runtime_wire::agent::AgentHomeRemoveRequest,
    ) -> Self {
        Self {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            payload_sha256: request.request_sha256.clone(),
            subject: Subject::RemoveAgentHome {
                agent_id: request.agent_id.as_str().into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveAgent {
    pub agent_id: String,
    pub cwd: String,
    pub home: String,
}
