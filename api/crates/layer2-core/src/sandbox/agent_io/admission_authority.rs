use super::*;

impl AgentCommandService {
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
        Ok(result??
            .filter(|record| record.receipt.envelope.source.kind == request.envelope.source.kind))
    }

    /// Revalidate operation visibility before returning an older adapter's
    /// exact receipt. Input validation and execution custody are deliberately
    /// separate: a historical validation/refusal receipt is still replayable.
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
    pub async fn authorize_intent_opening(
        &self,
        context: &CallerContext,
        credential: &str,
        agent_id: &AgentId,
        command: &AgentCommand,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        if !context.validate_principal() || context.actor.ordinary_subject().is_none() {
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

    pub(in crate::sandbox::agent_io) async fn fence(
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

    pub(in crate::sandbox::agent_io) async fn with_authority_bound<T>(
        &self,
        authorized: &AuthorizedResource,
        capability: ResourceCapability,
        work: impl std::future::Future<Output = T>,
    ) -> Result<T, CommandAdmissionError> {
        authorized
            .decision
            .require(capability)
            .map_err(ResourceAccessError::from)?;
        let deadline = authorized
            .decision
            .revalidation_deadline(capability)
            .map_or(tokio::time::Instant::now() + IO_BOUND, |deadline| {
                deadline.min(tokio::time::Instant::now() + IO_BOUND)
            });
        let result = tokio::time::timeout_at(deadline, work).await;
        authorized
            .decision
            .require(capability)
            .map_err(ResourceAccessError::from)?;
        result.map_err(|_| CommandLedgerError::Unavailable.into())
    }
}
