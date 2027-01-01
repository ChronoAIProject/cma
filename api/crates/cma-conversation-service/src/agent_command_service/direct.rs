//! Single-transaction personal-owner command admission folding opening lineage,
//! policy, standing, outer claim insert, and command reservation into one tx.
use super::{
    admission_rules::{direct_caller, direct_command, direct_supported, own_command, Direct},
    prepare::validate_submission,
    record::{caller, credential as credential_kind, left, new_response, predecessor, source_kind},
    *,
};
use layer2_core::{rfc3339_at, Capability, OperationClaim, SubjectId};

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
    // formal: core — Say whether this composition can admit a personal command in one transaction. | AgentCommandStore and ResourceAccessService | Ask both parts for their support. | agent_command_service::admission_rules::direct_supported
    pub fn supports_direct_personal_admission(&self) -> bool {
        direct_supported(
            self.model_credit_required,
            self.store.supports_folded_outer_claim(),
            self.access.supports_direct_personal_command_admission(),
        )
    }

    /// Enforce opening account standing on invalid-body paths even when
    /// ingress middleware deferred standing to the direct command fast path.
    // formal: no decision — Require the account standing of the opening request.
    pub async fn require_opening_standing(
        &self,
        subject: &SubjectId,
        opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    ) -> Result<(), ResourceAccessError> {
        self.access.require_opening_standing(subject, opening).await
    }

    /// Attempt direct personal-owner command admission in a single snapshot
    /// transaction. Any non-personal, shared, policy-bearing, replay, error,
    /// or custody-creation case returns `Fallback` with zero committed writes.
    // formal: core — Admit a personal command in one transaction, or leave it to the ordinary path without a write. | AgentCommandStore | Every condition that does not hold is a fallback and not a refusal. The stored command must carry the identifier of this attempt. Also decided by agent_command_service::admission_rules::direct_command, agent_command_service::admission_rules::own_command, agent_command_service::queue_rules::opens_response. | agent_command_service::admission_rules::direct_caller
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
        if !self.supports_direct_personal_admission() {
            return Ok(DirectPersonalAdmission::Fallback);
        }
        if !context.validate_principal() {
            return Ok(DirectPersonalAdmission::Fallback);
        }
        let now = tokio::time::Instant::now();
        if !direct_caller(Direct {
            work: work(&submission.command),
            answered_by_person: matches!(ApprovalOrigin::current(), Some(ApprovalOrigin::Person)),
            expected_revision: submission.expected_agent_revision,
            requested_model: submission.requested_model.as_deref(),
            may_use_sandboxes: context
                .caller
                .authorization
                .allows(Capability::UseOwnSandboxes),
            credential: credential_kind(&context.credential_source),
            caller: caller(&context.actor),
            actor: context
                .actor
                .ordinary_subject()
                .map(|subject| subject.as_str()),
            subject: context.caller.subject.as_str(),
            credential_left: context
                .credential_deadline()
                .map(|deadline| left(deadline, now)),
        }) {
            return Ok(DirectPersonalAdmission::Fallback);
        }
        let Ok(validated) = validate_submission(context, source, submission) else {
            return Ok(DirectPersonalAdmission::Fallback);
        };
        if !direct_command(
            &validated.key_sha256,
            &expected_key_sha256,
            self.require_model_credit(&validated.command).is_err(),
            validated.command.task_acceptance().is_some(),
            predecessor(&admission_predecessor(&validated.command)),
        ) {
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
        let response_id = new_response(&validated.command);
        let store_request = DirectPersonalCommandRequest {
            caller: context.caller.clone(),
            actor: context.actor.clone(),
            source_kind: source_kind(source),
            agent_id: validated.submission.agent_id,
            command: validated.command,
            command_id: command_id.clone(),
            response_id,
            request_fingerprint,
            authorization: direct_auth.authorization,
            key_sha256: validated.key_sha256,
            admitted_at: rfc3339_at(validated.started_at),
            queue_deadline: rfc3339_at(validated.started_at + COMMAND_QUEUE_LIFETIME),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            authority_deadline: context.credential_deadline(),
            claim,
            outcome,
            confirm_authority: std::sync::Mutex::new(Some(direct_auth.confirm)),
            authority_is_current: direct_auth.is_current,
        };
        match bounded(self.store.reserve_direct_personal_command(store_request)).await?? {
            DirectPersonalCommandOutcome::Committed(record) => {
                if !own_command(
                    record.receipt.envelope.command_id.as_str(),
                    command_id.as_str(),
                ) {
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
