use super::{
    admission_rules::same_authority,
    caller_rules::{lookup_custody, Custody},
    record::{authority, credential as credential_kind, known},
    *,
};

impl AgentCommandService {
    /// Recover only an already admitted exact request under fresh mutation
    /// authority. This never reserves a key or creates work for an ambiguous
    /// pre-migration operation whose execution may have happened elsewhere.
    // formal: no decision — Look for the receipt under the authority of an admission.
    pub async fn lookup_admitted(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        self.lookup_admitted_with_custody(
            context,
            credential,
            source,
            submission,
            Custody::Admission,
        )
        .await
    }

    /// Observe an independent bearer's receipt using its original key namespace
    /// and current authority. Other credential types retain their lookup path.
    // formal: core — Look for the receipt under the authority that fits the credential. | Access context of cma-access | Read the kind of the credential. | agent_command_service::caller_rules::lookup_custody
    pub async fn lookup_admitted_read_only(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let custody = lookup_custody(credential_kind(&context.credential_source));
        self.lookup_admitted_with_custody(context, credential, source, submission, custody)
            .await
    }

    // formal: no decision — Prepare the command and look for its receipt. A receipt authority is checked again with the same context.
    async fn lookup_admitted_with_custody(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        custody: Custody,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare_with_custody(context, credential, source, submission, custody)
            .await?;
        let receipt = matches!(custody, Custody::Receipt).then_some((context, credential));
        self.lookup_prepared(&authorized, &request, receipt).await
    }

    // formal: core — Return the receipt of the same command. | ResourceAccessService and AgentCommandStore | The provider is asked again after the read, and the resource is fenced after the provider. The replay checks the whole intent. | agent_command_service::admission_rules::same_authority
    pub(super) async fn lookup_prepared(
        &self,
        authorized: &AuthorizedResource,
        request: &CommandReservation,
        receipt: Option<(&CallerContext, &str)>,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let target = ResourceTarget::Agent {
            agent_id: request.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.envelope.command);
        let record = self
            .read_admitted(authorized, &target, capability, request)
            .await?;
        if let Some((context, credential)) = receipt {
            // A live provider grant can change while the receipt read waits.
            // Fence the resource again after the provider check.
            let latest = self
                .with_authority_bound(
                    authorized,
                    capability,
                    self.authority.input_receipt_authority(
                        context,
                        credential,
                        &request.envelope.owner,
                    ),
                )
                .await;
            self.fence(authorized, &target, capability).await?;
            if !same_authority(
                authority(&latest??),
                authority(&request.envelope.authorization),
            ) {
                return Err(CommandAuthorizationError::Revoked.into());
            }
            request.require_current_authority()?;
        }
        let Some(record) = record else {
            return Ok(None);
        };
        let CommandReservationResult::Existing(record) = request.replay(record)? else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Ok(Some(CommandStatusView::from_record(&record)))
    }

    // formal: core — Read the receipt of this key and keep it only for the same interface. | ResourceAccessService and AgentCommandStore | The read is fenced before its answer or its error is used. | agent_command_service::caller_rules::same_interface
    pub(super) async fn read_admitted(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
        request: &CommandReservation,
    ) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        let result = self
            .with_authority_bound(
                authorized,
                capability,
                self.store
                    .get_admitted_command(&request.scope(), &request.key_sha256),
            )
            .await;
        self.fence(authorized, target, capability).await?;
        Ok(result??.filter(|record| {
            same_interface(
                interface(record.receipt.envelope.source.kind),
                interface(request.envelope.source.kind),
            )
        }))
    }

    /// Revalidate operation visibility before returning an older adapter's
    /// exact receipt. Input validation and execution custody are deliberately
    /// separate: a historical validation/refusal receipt is still replayable.
    // formal: no decision — Authorize the operation and fence it at once.
    pub async fn authorize_intent(
        &self,
        context: &CallerContext,
        credential: &str,
        agent_id: &AgentId,
        command: &AgentCommand,
    ) -> Result<(), CommandAdmissionError> {
        let authorized = self
            .authorize_intent_opening(context, credential, agent_id, command, None)
            .await?;
        self.fence_intent(&authorized, agent_id, command).await
    }

    /// Authorize an operation intent and return the live resource snapshot for
    /// reuse across the same request's admission or replay fence.
    // formal: core — Authorize the operation of a known caller. | ResourceAccessService | A caller that is not known is told that the resource does not exist. | agent_command_service::caller_rules::known_caller
    pub async fn authorize_intent_opening(
        &self,
        context: &CallerContext,
        credential: &str,
        agent_id: &AgentId,
        command: &AgentCommand,
        opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        if !known(context) {
            return Err(ResourceAccessError::Access(AccessError::NotFound).into());
        }
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let capability = command_capability(command);
        bounded(self.access.authorize_for_purpose_with_opening_standing(
            context,
            Some(credential),
            &target,
            capability,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
            opening,
        ))
        .await?
        .map_err(Into::into)
    }

    /// Final revalidation fence for an intent whose outer idempotency receipt
    /// is about to be replayed or refused.
    // formal: no decision — Fence the capability of the command on its Agent.
    pub async fn fence_intent(
        &self,
        authorized: &AuthorizedResource,
        agent_id: &AgentId,
        command: &AgentCommand,
    ) -> Result<(), CommandAdmissionError> {
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let capability = command_capability(command);
        self.fence(authorized, &target, capability).await
    }

    // formal: no decision — Validate the read result within the authority and return its refusal.
    pub(super) async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<(), CommandAdmissionError> {
        self.with_authority_bound(
            authorized,
            capability,
            self.access
                .validate_read_result(authorized, target, capability),
        )
        .await??;
        Ok(())
    }

    // formal: core — Run the work while the decision grants the capability. | Access decision of cma-access and Tokio clock | The capability is required before the work and again after it. The refusal of the second check wins over the end of the bound. | agent_command_service::caller_rules::first_end
    pub(super) async fn with_authority_bound<T>(
        &self,
        authorized: &AuthorizedResource,
        capability: ResourceCapability,
        work: impl std::future::Future<Output = T>,
    ) -> Result<T, CommandAdmissionError> {
        authorized
            .decision
            .require(capability)
            .map_err(ResourceAccessError::from)?;
        let io_end = tokio::time::Instant::now() + IO_BOUND;
        let deadline = earlier(
            authorized.decision.revalidation_deadline(capability),
            Some(io_end),
        )
        .unwrap_or(io_end);
        let result = tokio::time::timeout_at(deadline, work).await;
        authorized
            .decision
            .require(capability)
            .map_err(ResourceAccessError::from)?;
        result.map_err(|_| CommandLedgerError::Unavailable.into())
    }
}
