use crate::sandbox::agent_io::AgentCommandPolicy as _;
use crate::rfc3339_at;
use crate::sandbox::store::SandboxMutationGuard;
use crate::sandbox::{Agent, AgentStatus, SandboxStatus};

use super::*;

pub(super) const QUEUE_LIFETIME: Duration = Duration::from_secs(300);
const REVIVAL_QUEUE_LIFETIME: Duration = Duration::from_secs(540);
const ACTIVE_TURN_QUEUE_LIFETIME: Duration = Duration::from_secs(1_800);

impl CommandReservation {
    pub(in crate::sandbox::agent_io) fn with_admission_queue_deadline(
        mut self,
        agent: &Agent,
    ) -> Self {
        if self.binding.is_some() || self.envelope.has_startup_command_authority() {
            return self;
        }
        let lifetime = match self.parent.status {
            SandboxStatus::Paused | SandboxStatus::Reviving
                if self.envelope.is_interactive_followup() =>
            {
                REVIVAL_QUEUE_LIFETIME
            }
            SandboxStatus::Active
                if agent.status == AgentStatus::Working
                    && agent.conversation.active_turn.is_some()
                    && self.envelope.is_ordinary_append() =>
            {
                ACTIVE_TURN_QUEUE_LIFETIME
            }
            _ => return self,
        };
        let Some(start) = crate::seconds_from_rfc3339(&self.admitted_at) else {
            return self;
        };
        let admitted = SystemTime::UNIX_EPOCH + Duration::from_secs(start);
        if self.queue_deadline == rfc3339_at(admitted + QUEUE_LIFETIME) {
            self.queue_deadline = rfc3339_at(admitted + lifetime);
        }
        self
    }
}

pub(in crate::sandbox::agent_io) struct ValidatedSubmission {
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
        super::input::into_text(input.clone())?;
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
        let (authorized, validated) = self
            .authorize_submission(context, credential, source, submission)
            .await?;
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

    pub(in crate::sandbox::agent_io) async fn authorize_submission(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<(AuthorizedResource, ValidatedSubmission), CommandAdmissionError> {
        let validated = validate_submission(context, source, submission)?;
        let authorized = bounded(Box::pin(
            self.access.authorize_for_purpose_with_opening_standing(
                context,
                Some(credential),
                &validated.target,
                validated.capability,
                AccessPurpose::Mutation {
                    started_at: validated.started_at,
                },
                None,
            ),
        ))
        .await??;
        Ok((authorized, validated))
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

    pub(in crate::sandbox::agent_io) async fn prepare_paired_message(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        control: (AuthorizedResource, ValidatedSubmission),
        submission: CommandSubmission,
    ) -> Result<[(AuthorizedResource, CommandReservation); 2], CommandAdmissionError> {
        let (control_access, control) = control;
        let (message_access, message) = self
            .authorize_submission(context, credential, source, submission)
            .await?;
        let owner = control.owner(&control_access)?;
        if control.target != message.target || message.owner(&message_access)? != owner {
            return Err(CommandLedgerError::Conflict.into());
        }

        // Custody selects the caller's credential for this owner. Both policy
        // decisions are current when the single atomic operation captures it.
        let custody = self
            .with_authority_bound(
                &control_access,
                control.capability,
                self.with_authority_bound(
                    &message_access,
                    message.capability,
                    self.authority
                        .command_admission_authority(context, credential, &owner),
                ),
            )
            .await;
        let failed = !matches!(custody, Ok(Ok(Ok(_))));
        if failed {
            self.fence(&control_access, &control.target, control.capability)
                .await?;
        }
        if failed || self.require_model_credit(&message.command).is_err() {
            self.fence(&message_access, &message.target, message.capability)
                .await?;
        }
        let custody = custody???;
        Ok([
            control.reservation(control_access, context, owner.clone(), custody.clone())?,
            message.reservation(message_access, context, owner, custody)?,
        ])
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
        let target = &validated.target;
        let capability = validated.capability;
        let owner = validated.owner(&authorized)?;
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
            self.fence(&authorized, target, capability).await?;
        }
        let authority = authority??;
        validated.reservation(authorized, context, owner, authority)
    }
}

impl ValidatedSubmission {
    fn owner(&self, access: &AuthorizedResource) -> Result<AgentOwner, ResourceAccessError> {
        Ok(access.snapshot.scope(&self.target)?.owner)
    }

    fn reservation(
        self,
        authorized: AuthorizedResource,
        context: &CallerContext,
        owner: AgentOwner,
        authority: AgentAuthorizationRevision,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        let ValidatedSubmission {
            source,
            started_at,
            command,
            key_sha256,
            capability,
            target,
            submission,
        } = self;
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
        }
        .with_admission_queue_deadline(agent);
        Ok((authorized, request))
    }
}
