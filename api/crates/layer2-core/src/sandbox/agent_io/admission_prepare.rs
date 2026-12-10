use crate::rfc3339_at;
use crate::sandbox::store::SandboxMutationGuard;

use super::*;

pub(super) const QUEUE_LIFETIME: Duration = Duration::from_secs(300);

pub(super) struct ValidatedSubmission {
    pub(super) started_at: SystemTime,
    source: CommandSubmissionSource,
    pub(super) command: AgentCommand,
    pub(super) key_sha256: String,
    pub(super) capability: ResourceCapability,
    pub(super) target: ResourceTarget,
    pub(super) submission: CommandSubmission,
}

pub(super) fn validate_submission(
    context: &CallerContext,
    source: CommandSubmissionSource,
    submission: CommandSubmission,
) -> Result<ValidatedSubmission, CommandAdmissionError> {
    let started_at = SystemTime::now();
    if !context.validate_principal() || context.actor.ordinary_subject().is_none() {
        return Err(ResourceAccessError::Access(AccessError::NotFound).into());
    }
    if matches!(
        &context.actor,
        AgentActor::Api {
            delegation_id: Some(_),
            ..
        }
    ) && !matches!(source, CommandSubmissionSource::Api)
    {
        return Err(ResourceAccessError::Access(AccessError::NotFound).into());
    }
    let command = submission.command.canonical()?;
    // Current runtime content support must not silently discard attachments.
    if let AgentCommand::Message { input, .. } | AgentCommand::Steer { input } = &command {
        input.clone().into_text()?;
    }
    let key_sha256 = command_key_digest(&submission.idempotency_key)?;
    if submission.expected_agent_revision == Some(0) {
        return Err(CommandLedgerError::Invalid.into());
    }
    let capability = command_capability(&command);
    let target = ResourceTarget::Agent {
        agent_id: submission.agent_id.clone(),
    };
    Ok(ValidatedSubmission {
        source,
        started_at,
        command,
        key_sha256,
        capability,
        target,
        submission,
    })
}

impl AgentCommandService {
    pub(in crate::sandbox::agent_io) async fn prepare(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        self.prepare_with_custody(
            context,
            credential,
            source,
            submission,
            CustodyUse::Admission,
        )
        .await
    }

    pub(super) async fn prepare_with_custody(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        custody: CustodyUse,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        let validated = validate_submission(context, source, submission)?;
        let authorized = bounded(self.access.authorize(
            context,
            Some(credential),
            &validated.target,
            validated.capability,
            AccessPurpose::Mutation {
                started_at: validated.started_at,
            },
        ))
        .await??;
        let fence_after_authority_success = self.require_model_credit(&validated.command).is_err();
        self.prepare_validated(
            authorized,
            validated,
            context,
            credential,
            custody,
            fence_after_authority_success,
        )
        .await
    }

    pub(in crate::sandbox::agent_io) async fn prepare_authorized(
        &self,
        authorized: AuthorizedResource,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        fence_after_authority_success: bool,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        let validated = validate_submission(context, source, submission)?;
        self.prepare_validated(
            authorized,
            validated,
            context,
            credential,
            CustodyUse::Admission,
            fence_after_authority_success,
        )
        .await
    }

    async fn prepare_validated(
        &self,
        authorized: AuthorizedResource,
        validated: ValidatedSubmission,
        context: &CallerContext,
        credential: &str,
        custody: CustodyUse,
        fence_after_authority_success: bool,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        let ValidatedSubmission {
            source,
            started_at,
            command,
            key_sha256,
            capability,
            target,
            submission,
        } = validated;
        let owner = authorized
            .snapshot
            .scope(&target)
            .map_err(ResourceAccessError::from)?
            .owner;
        let authority = self
            .with_authority_bound(
                &authorized,
                capability,
                match custody {
                    CustodyUse::Admission => self
                        .authority
                        .command_admission_authority(context, credential, &owner),
                    CustodyUse::Receipt => self
                        .authority
                        .input_receipt_authority(context, credential, &owner),
                },
            )
            .await;
        if fence_after_authority_success || !matches!(authority, Ok(Ok(_))) {
            // Fence authority failures too, so a concurrent policy change cannot be
            // hidden by the result of unrelated provider IO.
            self.fence(&authorized, &target, capability).await?;
        }
        let authority = authority??;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        if submission
            .requested_model
            .as_ref()
            .is_some_and(|requested| agent.selected_model().as_ref() != Some(requested))
        {
            return Err(CommandAdmissionError::ModelMismatch);
        }
        let command_id = AgentCommandId::generate();
        let queue_lifetime = if matches!(command, AgentCommand::Message { .. }) {
            authorized
                .binding_authority()
                .map_or(QUEUE_LIFETIME, |authority| {
                    Duration::from_secs(u64::from(
                        authority.binding.profile.effective_queue_lifetime_seconds(),
                    ))
                })
        } else {
            QUEUE_LIFETIME
        };
        let request = CommandReservation {
            binding: authorized.binding_authority().cloned(),
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: command_id.clone(),
                agent_id: agent.id.clone(),
                owner,
                actor: context.actor.clone(),
                source: AgentCommandSource {
                    kind: match source {
                        CommandSubmissionSource::UserInterface => AgentSourceKind::UserInterface,
                        CommandSubmissionSource::Api => AgentSourceKind::Api,
                    },
                    reference: command_id.to_string(),
                },
                correlation_id: command_id.to_string(),
                request_fingerprint: command.fingerprint()?,
                authorization: authority,
                command: command.clone(),
            },
            key_sha256,
            response_id: matches!(command, AgentCommand::Message { .. })
                .then(AgentResponseId::generate),
            admitted_at: rfc3339_at(started_at),
            queue_deadline: rfc3339_at(started_at + queue_lifetime),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            expected_agent_revision: submission.expected_agent_revision.unwrap_or(agent.revision),
            parent: SandboxMutationGuard::capture(&authorized.snapshot.lineage.sandbox),
            policy: authorized.snapshot.fence(),
            authority_deadline: match (
                authorized.decision.revalidation_deadline(capability),
                context.credential_deadline(),
            ) {
                (Some(left), Some(right)) => Some(left.min(right)),
                (left, right) => left.or(right),
            },
            admission_audit: Some(authorized.authorization_audit(
                &context.actor,
                &target,
                capability,
            )?),
        };
        Ok((authorized, request))
    }
}
