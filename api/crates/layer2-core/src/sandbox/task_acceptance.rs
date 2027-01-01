use crate::ids::AgentCommandId;

use super::answer_deliverables::{AnswerDeliverableReading, DeliverableResource, DeliverableStatus};
use cma_sandbox_domain::task_acceptance_records::TaskDeliveryReading;
use super::AgentOperationError;

const MAX_REQUIREMENTS: usize = 16;
const MAX_STEP_TITLE_BYTES: usize = 160;
const MAX_OUTPUT_PATH_BYTES: usize = 512;

pub(super) fn permits_admission(
    policy: &super::task_experience::TaskExperiencePolicy,
    context: &crate::resource_access::CallerContext,
    command: &super::agent_io::AgentCommandEnvelope,
) -> bool {
    command.command.task_acceptance().is_none()
        || (matches!(&command.owner, super::agent_io::AgentOwner::Person { subject } if subject == &context.caller.subject)
            && policy.allows(
                &context.caller.subject,
                super::task_experience::TaskExperienceCapability::TaskAcceptanceAdmission,
            ))
}

pub use cma_conversation_types::sandbox::task_acceptance::{
    TaskAcceptanceAction, TaskAcceptanceIntent, TaskRequirement, TaskRequirementEvidence,
};

pub use cma_sandbox_domain::task_acceptance_records::{
    TaskAcceptance, TaskAcceptanceReason, TaskAcceptanceSummary, TaskAcceptanceVerdict,
};
pub(super) use cma_sandbox_domain::task_acceptance_records::task_acceptance_eligible;

pub(super) fn bind_task_acceptance(
    previous: Option<&TaskAcceptance>,
    intent: &TaskAcceptanceIntent,
    command_id: &AgentCommandId,
    turn_sequence: u64,
) -> Result<TaskAcceptance, AgentOperationError> {
    TaskAcceptance::bind(
        previous,
        intent,
        command_id,
        turn_sequence,
        AgentOperationError::Conflict,
        TaskAcceptanceIntentPolicy::canonical,
    )
}

fn delivery_reading(reading: &AnswerDeliverableReading) -> TaskDeliveryReading<'_> {
    TaskDeliveryReading {
        turn_sequence: reading.turn_sequence,
        answer_id: &reading.answer_id,
        delivery_id: &reading.item.id,
        resource: &reading.item.reference.resource,
    }
}

pub(super) trait TaskDeliveryPolicy {
    fn accept_delivery(&mut self, reading: &AnswerDeliverableReading, at: &str) -> bool;
    fn confirmed(&self, reading: &AnswerDeliverableReading) -> bool;
}

impl TaskDeliveryPolicy for TaskAcceptance {
    fn accept_delivery(&mut self, reading: &AnswerDeliverableReading, at: &str) -> bool {
        matches!(reading.item.status, DeliverableStatus::Ready | DeliverableStatus::VersionChanged)
            && self.record_delivery(&delivery_reading(reading), at)
    }

    fn confirmed(&self, reading: &AnswerDeliverableReading) -> bool {
        self.has_delivery_receipt(&delivery_reading(reading))
    }
}

pub trait TaskAcceptanceIntentPolicy {
    fn canonical(&self) -> Result<TaskAcceptanceIntent, AgentOperationError>;
}

impl TaskAcceptanceIntentPolicy for TaskAcceptanceIntent {
    fn canonical(&self) -> Result<Self, AgentOperationError> {
        let invalid =
            || AgentOperationError::InvalidRequest("Invalid task acceptance contract".into());
        if self.version != 1 {
            return Err(invalid());
        }
        let mut intent = self.clone();
        match &mut intent.action {
            TaskAcceptanceAction::Declare { requirements } => {
                if requirements.is_empty() || requirements.len() > MAX_REQUIREMENTS {
                    return Err(invalid());
                }
                for requirement in requirements.iter() {
                    if !safe_id(&requirement.id)
                        || !valid_requirement_evidence(&requirement.evidence)
                    {
                        return Err(invalid());
                    }
                }
                requirements.sort_by(|left, right| left.id.cmp(&right.id));
                for (index, item) in requirements.iter().enumerate() {
                    if requirements[..index].iter().any(|previous| {
                        previous.id == item.id || previous.evidence == item.evidence
                    }) {
                        return Err(invalid());
                    }
                }
            }
            TaskAcceptanceAction::Retry {
                task_id,
                after_turn_sequence,
            } => {
                if !safe_id(task_id.as_str()) || *after_turn_sequence == 0 {
                    return Err(invalid());
                }
            }
        }
        Ok(intent)
    }
}

fn valid_requirement_evidence(evidence: &TaskRequirementEvidence) -> bool {
    match evidence {
        TaskRequirementEvidence::PlanStep { title } => {
            !title.is_empty()
                && title.trim() == title
                && title.len() <= MAX_STEP_TITLE_BYTES
                && !title.chars().any(char::is_control)
        }
        TaskRequirementEvidence::Deliverable { resource } => match resource {
            DeliverableResource::LiveFile { path } => {
                !path.is_empty()
                    && path.len() <= MAX_OUTPUT_PATH_BYTES
                    && layer3_adapter::valid_agent_file_path(path)
            }
            DeliverableResource::AgentArtifact { id } => {
                super::agent_artifacts::valid_artifact_id(id)
            }
            DeliverableResource::Document { id, revision } => {
                crate::document_artifacts::valid_id(id, "doc_") && *revision > 0
            }
        },
    }
}

fn safe_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
