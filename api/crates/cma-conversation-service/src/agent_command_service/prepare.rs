use super::{
    admission_rules::{own_command, same_owner},
    caller_rules::{observed_revision, offered_model, submission_interface, Custody},
    queue_rules::{fences_custody, queue_seconds, reserved_revision},
    record::{caller, known, new_response, owner as owner_view, source_kind},
    *,
};
use layer2_core::{rfc3339_at, sandbox::store::SandboxMutationGuard};

pub(super) struct ValidatedSubmission {
    pub(super) started_at: SystemTime,
    source: CommandSubmissionSource,
    pub(super) command: AgentCommand,
    pub(super) key_sha256: String,
    pub(super) capability: ResourceCapability,
    pub(super) target: ResourceTarget,
    pub(super) submission: CommandSubmission,
}

// formal: core — Check the caller, the interface and the input of a command. | Command types of cma-types | The command brings its own canonical form, text, key and target. The order of the refusals is the order of the checks. Also decided by agent_command_service::caller_rules::known_caller, agent_command_service::caller_rules::observed_revision. | agent_command_service::caller_rules::submission_interface
pub(super) fn validate_submission(
    context: &CallerContext,
    source: CommandSubmissionSource,
    submission: CommandSubmission,
) -> Result<ValidatedSubmission, CommandAdmissionError> {
    let started_at = SystemTime::now();
    if !known(context) {
        return Err(ResourceAccessError::Access(AccessError::NotFound).into());
    }
    if !submission_interface(caller(&context.actor), interface(source_kind(source))) {
        return Err(ResourceAccessError::Access(AccessError::NotFound).into());
    }
    let command = submission.command.canonical()?;
    // Current runtime content support must not silently discard attachments.
    if let AgentCommand::Message { input, .. } | AgentCommand::Steer { input } = &command {
        agent_input_into_text(input.clone())?;
    }
    let key_sha256 = command_key_digest(&submission.idempotency_key)?;
    if !observed_revision(submission.expected_agent_revision) {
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
    // formal: no decision — Prepare the command under the authority of an admission.
    pub(super) async fn prepare(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        self.prepare_with_custody(context, credential, source, submission, Custody::Admission)
            .await
    }

    // formal: no decision — Authorize the command, then build its reservation. Money asks for one more fence.
    pub(super) async fn prepare_with_custody(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        custody: Custody,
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

    // formal: no decision — Check the command, then authorize it on its target.
    pub(super) async fn authorize_submission(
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

    // formal: no decision — Check the command, then build its reservation under the given authority.
    pub(super) async fn prepare_authorized(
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
            Custody::Admission,
            fence_after_authority_success,
        )
        .await
    }

    // formal: core — Prepare a Stop and its message for one owner. | ResourceAccessService and the admission authority | The credential is asked once under both permissions. Each target is fenced before a refusal of the credential is reported. Also decided by agent_command_service::admission_rules::own_command, agent_command_service::queue_rules::fences_custody. | agent_command_service::admission_rules::same_owner
    pub(super) async fn prepare_paired_message(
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
        if !own_command(
            message.submission.agent_id.as_str(),
            control.submission.agent_id.as_str(),
        ) {
            return Err(CommandLedgerError::Conflict.into());
        }
        if !same_owner(
            owner_view(&message.owner(&message_access)?),
            owner_view(&owner),
        ) {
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
        let confirmed = matches!(custody, Ok(Ok(Ok(_))));
        if fences_custody(false, confirmed) {
            self.fence(&control_access, &control.target, control.capability)
                .await?;
        }
        if fences_custody(
            self.require_model_credit(&message.command).is_err(),
            confirmed,
        ) {
            self.fence(&message_access, &message.target, message.capability)
                .await?;
        }
        let custody = custody???;
        Ok([
            control.reservation(control_access, context, owner.clone(), custody.clone())?,
            message.reservation(message_access, context, owner, custody)?,
        ])
    }

    // formal: core — Ask for the authority of the command and build its reservation. | ResourceAccessService and the admission authority | A failed authority is fenced before it is reported. | agent_command_service::queue_rules::fences_custody
    async fn prepare_validated(
        &self,
        authorized: AuthorizedResource,
        validated: ValidatedSubmission,
        context: &CallerContext,
        credential: &str,
        custody: Custody,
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
                    Custody::Admission => self
                        .authority
                        .command_admission_authority(context, credential, &owner),
                    Custody::Receipt => self
                        .authority
                        .input_receipt_authority(context, credential, &owner),
                },
            )
            .await;
        if fences_custody(
            fence_after_authority_success,
            matches!(authority, Ok(Ok(_))),
        ) {
            // Fence authority failures too, so a concurrent policy change cannot be
            // hidden by the result of unrelated provider IO.
            self.fence(&authorized, target, capability).await?;
        }
        let authority = authority??;
        validated.reservation(authorized, context, owner, authority)
    }
}

impl ValidatedSubmission {
    // formal: no decision — Read the owner of the target.
    fn owner(&self, access: &AuthorizedResource) -> Result<AgentOwner, ResourceAccessError> {
        Ok(access.snapshot.scope(&self.target)?.owner)
    }

    // formal: core — Build the reservation from the one observation of its authority. | Clock, random identifiers and records of Layer 2 | Every observed value comes from the same snapshot. A binding may only change the queue time. Also decided by agent_command_service::caller_rules::offered_model, agent_command_service::queue_rules::reserved_revision, agent_command_service::queue_rules::opens_response, agent_command_service::caller_rules::first_end. | agent_command_service::queue_rules::queue_seconds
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
        if !offered_model(
            submission.requested_model.as_deref(),
            agent.selected_model().as_deref(),
        ) {
            return Err(CommandAdmissionError::ModelMismatch);
        }
        let command_id = AgentCommandId::generate();
        let queue_lifetime = Duration::from_secs(queue_seconds(
            work(&command),
            authorized
                .binding_authority()
                .map(|authority| authority.binding.profile.effective_queue_lifetime_seconds()),
            COMMAND_QUEUE_LIFETIME.as_secs(),
        ));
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
                    kind: source_kind(source),
                    reference: command_id.to_string(),
                },
                correlation_id: command_id.to_string(),
                request_fingerprint: command.fingerprint()?,
                authorization: authority,
                command: command.clone(),
            },
            key_sha256,
            response_id: new_response(&command),
            admitted_at: rfc3339_at(started_at),
            queue_deadline: rfc3339_at(started_at + queue_lifetime),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            expected_agent_revision: reserved_revision(
                submission.expected_agent_revision,
                agent.revision,
            ),
            parent: SandboxMutationGuard::capture(&authorized.snapshot.lineage.sandbox),
            policy: authorized.snapshot.fence(),
            authority_deadline: earlier(
                authorized.decision.revalidation_deadline(capability),
                context.credential_deadline(),
            ),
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
