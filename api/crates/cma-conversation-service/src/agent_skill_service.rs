use crate::service_skill::rules::{
    first_skill_reference, pending_skill_reference, skill_plan, Skill, SkillHistory, SkillPlan,
};
use layer2_core::sandbox::AgentLogKind;
use layer2_core::{now_rfc3339, AgentId, Caller};
use super::{AgentOperationError, AgentOperationService, MAX_OPERATION_COMMIT_RETRIES};
use layer2_core::sandbox::{Agent, AgentSkillInstallStatus, SandboxStatus};
use layer2_core::sandbox::agent_live_skills::{
    admitted_intent, effective, idle, skill_count, valid_reference, MAX_ATTEMPTS, MAX_SKILLS,
};
use layer2_core::profiles::{SkillRef, SkillSource};

const _: () = assert!(MAX_SKILLS == 32 && MAX_ATTEMPTS == 128);

// formal: no decision — Borrow the original identifier and optional version of the single supported source.
fn skill(reference: &SkillRef) -> Skill<'_> {
    let SkillSource::Ornn = reference.source;
    Skill {
        id: reference.id.as_str(),
        version: reference.version.as_deref(),
    }
}

impl AgentOperationService {
    /// Default-closed admission policy. Existing work and exact accepted retries remain readable.
    // formal: no decision — Retain the supplied upgrade setting and clone the existing receiver ports.
    pub fn with_skill_upgrades_enabled(&self, enabled: bool) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            skill_upgrades_enabled: enabled,
            model_credit_required: self.model_credit_required,
            model_funding: self.model_funding.clone(),
            funded_message: self.funded_message.clone(),
            instruction_policy: self.instruction_policy.clone(),
            settings_authority: self.settings_authority.clone(),
            command_claim: self.command_claim.clone(),
            execution_authority: self.execution_authority.clone(),
            trigger_authority: self.trigger_authority.clone(),
            connections: self.connections.clone(),
            store: self.store.clone(),
            runtimes: self.runtimes.clone(),
        })
    }
    // formal: no decision — Read the retained upgrade setting.
    pub fn skill_upgrades_enabled(&self) -> bool {
        self.skill_upgrades_enabled
    }
    // formal: core — Preserve live skill admission, idempotency and capacity using exact retained history. | service_skill::rules::skill_plan
    pub async fn install_skill(
        &self,
        caller: &Caller,
        id: &AgentId,
        reference: SkillRef,
    ) -> Result<Agent, AgentOperationError> {
        self.require_owner_authority(caller)?;
        if !valid_reference(&reference) {
            return Err(AgentOperationError::InvalidRequest(
                "choose a valid skill and exact version".into(),
            ));
        }
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            let requested = skill(&reference);
            let attempts: Vec<_> = current.work.live_skills.iter()
                .map(|item| skill(&item.reference))
                .collect();
            let profile: Vec<_> = current.profile.content.skills.iter().map(skill).collect();
            let history = SkillHistory {
                pending: pending_skill_reference(current.work.live_skills.last()
                    .map(|item| (skill(&item.reference), item.status))),
                installed: effective(&current.work, &reference.id).map(|material| {
                    let SkillSource::Ornn = material.source;
                    Skill {
                        id: material.id.as_str(),
                        version: Some(material.version.as_str()),
                    }
                }),
                first_attempt: first_skill_reference(requested.id, &attempts),
                profile: first_skill_reference(requested.id, &profile).map(|item| item.id),
                distinct: skill_count(&current.work, &current.profile.content.skills),
                attempts: current.work.live_skills.len(),
                idle: idle(&current),
            };
            match skill_plan(requested, history, self.skill_upgrades_enabled) {
                SkillPlan::Current => return Ok(current),
                SkillPlan::UpgradeDisabled => {
                    return Err(AgentOperationError::SkillUpgradeDisabled)
                }
                SkillPlan::Busy => {
                    return Err(AgentOperationError::StatusConflict {
                        status: current.status,
                    })
                }
                SkillPlan::FailedBefore => {
                    return Err(AgentOperationError::InvalidRequest(
                        "previous skill installation failed; no confirmed version to upgrade"
                            .into(),
                    ))
                }
                SkillPlan::MissingMaterial => {
                    return Err(AgentOperationError::InvalidRequest(
                        "previous skill material is unavailable".into(),
                    ))
                }
                SkillPlan::Capacity => {
                    return Err(AgentOperationError::InvalidRequest(
                        "skill limit reached".into(),
                    ))
                }
                SkillPlan::HistoryFull => return Err(AgentOperationError::SkillHistoryFull),
                SkillPlan::Admit => {}
            }
            let parent_snapshot = self.connected_parent(&current, parent_snapshot).await?;
            let (parent, queues) = self.check_parent_admission(&current, &parent_snapshot)?;
            // A ready child can precede the parent's final active publication.
            // Skill stores only admit an active parent; do not spin on a
            // deterministic store refusal and misreport it as an operation lock.
            if queues || parent.status != SandboxStatus::Active {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            let at = now_rfc3339();
            let mut next = current.clone();
            next.work
                .live_skills
                .push(admitted_intent(&current, reference.clone()));
            next.work.settle(at.clone());
            let logs = vec![AgentLogKind::SkillInstallationChanged {
                skill_id: reference.id.as_str().into(),
                status: AgentSkillInstallStatus::Pending,
            }];
            match self
                .commit_admission(&current, next, logs, at, parent)
                .await
            {
                Ok((agent, _)) => return Ok(agent),
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        // Revision contention does not prove that another operation owns this
        // Agent. Keep the bounded retry, but do not project it as a busy Agent.
        Err(AgentOperationError::Unavailable(
            "skill admission could not commit after concurrent changes; retry the request".into(),
        ))
    }
}
