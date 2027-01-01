//! Single-transaction personal-owner command admission folding opening lineage,
//! policy, standing, outer claim insert, and command reservation into one tx.

use crate::sandbox::agent_io::AgentCommandPolicy as _;
use crate::resource_access::{CredentialSource, ResourceAccessError};
use crate::rfc3339_at;
use crate::{Capability, OperationClaim, SubjectId};

use super::prepare::{validate_submission, QUEUE_LIFETIME};
use super::*;

pub enum DirectPersonalAdmission {
    Committed(Box<CommandStatusView>),
    AccountDeletionInProgress,
    Fallback,
}

pub struct DirectPersonalRequest<'a> {
    pub context: &'a CallerContext,
    pub credential: &'a str,
    pub source: CommandSubmissionSource,
    pub submission: CommandSubmission,
    pub claim: OperationClaim,
    pub outcome: Vec<u8>,
    pub expected_key_sha256: String,
}

impl AgentCommandService {
    /// Whether this composition can verify personal-owner lineage, policy,
    /// standing, and outer claim inside one command reservation transaction.
    pub fn supports_direct_personal_admission(&self) -> bool {
        !self.model_credit_required
            && self.store.supports_folded_outer_claim()
            && self.access.supports_direct_personal_command_admission()
    }

    /// Enforce opening account standing on invalid-body paths even when
    /// ingress middleware deferred standing to the direct command fast path.
    pub async fn require_opening_standing(
        &self,
        subject: &SubjectId,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<(), ResourceAccessError> {
        self.access.require_opening_standing(subject, opening).await
    }

    /// Attempt direct personal-owner command admission in a single snapshot
    /// transaction. Any non-personal, shared, policy-bearing, replay, error,
    /// or custody-creation case returns `Fallback` with zero committed writes.
    pub async fn try_admit_direct_personal(
        &self,
        request: DirectPersonalRequest<'_>,
    ) -> Result<DirectPersonalAdmission, CommandAdmissionError> {
        let DirectPersonalRequest {
            context,
            credential,
            source,
            submission,
            claim,
            outcome,
            expected_key_sha256,
        } = request;
        // Key answers need the credential check in the ordinary reservation transaction.
        if (matches!(submission.command, AgentCommand::AnswerApproval { .. })
            && !matches!(ApprovalOrigin::current(), Some(ApprovalOrigin::Person)))
            || !self.supports_direct_personal_admission()
            || !context.validate_principal()
            || submission.expected_agent_revision.is_some()
            || submission.requested_model.is_some()
            || !context
                .caller
                .authorization
                .allows(Capability::UseOwnSandboxes)
            || context.credential_source == CredentialSource::Binding
            || matches!(
                context.credential_source,
                CredentialSource::RequestBoundRead { .. }
            )
            || context.actor.ordinary_subject() != Some(&context.caller.subject)
            || !matches!(
                &context.actor,
                AgentActor::Human { .. }
                    | AgentActor::Api {
                        delegation_id: None,
                        ..
                    }
            )
            || context
                .credential_deadline()
                .is_some_and(|deadline| tokio::time::Instant::now() >= deadline)
        {
            return Ok(DirectPersonalAdmission::Fallback);
        }
        let Ok(validated) = validate_submission(context, source, submission) else {
            return Ok(DirectPersonalAdmission::Fallback);
        };
        if validated.key_sha256 != expected_key_sha256
            || self.require_model_credit(&validated.command).is_err()
            || validated.command.task_acceptance().is_some()
            || !matches!(admission_predecessor(&validated.command), Ok(None))
        {
            return Ok(DirectPersonalAdmission::Fallback);
        }
        let Ok(request_fingerprint) = validated.command.fingerprint() else {
            return Ok(DirectPersonalAdmission::Fallback);
        };
        let Some(direct_auth) = self
            .authority
            .prepare_direct_personal_authority(context, credential)
        else {
            return Ok(DirectPersonalAdmission::Fallback);
        };
        let command_id = AgentCommandId::generate();
        let response_id = matches!(validated.command, AgentCommand::Message { .. })
            .then(AgentResponseId::generate);
        let source_kind = match source {
            CommandSubmissionSource::UserInterface => AgentSourceKind::UserInterface,
            CommandSubmissionSource::Api => AgentSourceKind::Api,
        };
        let store_request = DirectPersonalCommandRequest {
            caller: context.caller.clone(),
            actor: context.actor.clone(),
            source_kind,
            agent_id: validated.submission.agent_id,
            command: validated.command,
            command_id: command_id.clone(),
            response_id,
            request_fingerprint,
            authorization: direct_auth.authorization,
            key_sha256: validated.key_sha256,
            admitted_at: rfc3339_at(validated.started_at),
            queue_deadline: rfc3339_at(validated.started_at + QUEUE_LIFETIME),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            authority_deadline: context.credential_deadline(),
            claim,
            outcome,
            confirm_authority: std::sync::Mutex::new(Some(direct_auth.confirm)),
            authority_is_current: direct_auth.is_current,
        };
        match bounded(self.store.reserve_direct_personal_command(store_request)).await?? {
            DirectPersonalCommandOutcome::Committed(record) => {
                if record.receipt.envelope.command_id != command_id {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                self.notify_new_cancel(&record.receipt.envelope, &record)
                    .await;
                Ok(DirectPersonalAdmission::Committed(Box::new(
                    CommandStatusView::from_record(&record),
                )))
            }
            DirectPersonalCommandOutcome::AccountDeletionInProgress => {
                Ok(DirectPersonalAdmission::AccountDeletionInProgress)
            }
            DirectPersonalCommandOutcome::Fallback => Ok(DirectPersonalAdmission::Fallback),
        }
    }
}
