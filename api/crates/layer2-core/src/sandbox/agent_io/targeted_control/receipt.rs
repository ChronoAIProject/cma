use crate::resource_access::{
    AccessError, AccessPurpose, CallerContext, CredentialSource, ResourceAccessError,
    ResourceCapability, ResourceTarget,
};
use tokio::time::Instant;

use super::{TargetedControlStatusView, TargetedControlSubmission};
use crate::sandbox::agent_io::{
    command_key_digest, AgentCommand, AgentCommandService, CommandAdmissionError,
    CommandLedgerError,
};

impl AgentCommandService {
    /// An absent retained receipt carries no admission or refusal evidence.
    pub async fn observe_control_receipt(
        &self,
        context: &CallerContext,
        credential: &str,
        intent: TargetedControlSubmission,
        deadline: Instant,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        let credential_deadline = context.credential_deadline();
        let end = credential_deadline.map_or(deadline, |expiry| expiry.min(deadline));
        let result =
            tokio::time::timeout_at(end, self.read_control_receipt(context, credential, intent))
                .await;
        let now = Instant::now();
        if credential_deadline.is_some_and(|expiry| now >= expiry) {
            return Err(ResourceAccessError::Access(AccessError::NotFound).into());
        }
        if now >= end {
            return Err(CommandLedgerError::Unavailable.into());
        }
        result.map_err(|_| CommandLedgerError::Unavailable)?
    }

    async fn read_control_receipt(
        &self,
        context: &CallerContext,
        credential: &str,
        intent: TargetedControlSubmission,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        if !matches!(intent.command, AgentCommand::Interrupt) {
            return Err(CommandLedgerError::Invalid.into());
        }
        if !context.validate_principal()
            || context.actor.ordinary_subject().is_none()
            || matches!(
                context.credential_source,
                CredentialSource::Binding
                    | CredentialSource::IdentityProxy { .. }
                    | CredentialSource::RequestBoundRead { .. }
            )
        {
            return Err(ResourceAccessError::Access(AccessError::NotFound).into());
        }
        let key = command_key_digest(&intent.idempotency_key)?;
        let fingerprint = intent.target.fingerprint(
            &intent.agent_id,
            intent.expected_agent_revision,
            &intent.command,
        )?;
        let target = ResourceTarget::Agent {
            agent_id: intent.agent_id.clone(),
        };
        let capability = ResourceCapability::ViewHistory;
        let access = self.access.for_control_receipt();
        let allowed = access
            .authorize(
                context,
                Some(credential),
                &target,
                capability,
                AccessPurpose::Read,
            )
            .await?;
        let owner = allowed
            .snapshot
            .scope(&target)
            .map_err(ResourceAccessError::from)?
            .owner;
        let agent = allowed
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let authority = self
            .authority
            .control_receipt_authority(context, credential, &owner)
            .await?;
        let scope = authority.idempotency_scope(&intent.agent_id, intent.command.kind());
        let observed = async {
            let Some(saved) = self.store.read_control_receipt(&scope, &key).await? else {
                return Ok(None);
            };
            let envelope = &saved.record.receipt.envelope;
            if saved.record.scope() != scope || saved.record.key_sha256 != key {
                return Err(CommandLedgerError::Corrupt);
            }
            if envelope.owner != owner
                || envelope.actor != context.actor
                || envelope.agent_id != intent.agent_id
                || saved.binding.agent_created_at != agent.created_at
            {
                return Err(CommandLedgerError::NotFound);
            }
            saved.binding.validate(&saved.record)?;
            if saved.binding.request_fingerprint != fingerprint {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            let source = self
                .store
                .get_command(&saved.binding.response_command_id)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            saved.binding.validate_response(&saved.record, &source)?;
            let parse = |value: &str| {
                time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
                    .map_err(|_| CommandLedgerError::Corrupt)
            };
            if parse(&source.receipt.admitted_at)? < parse(&agent.created_at)? {
                return Err(CommandLedgerError::NotFound);
            }
            Ok(Some(TargetedControlStatusView::from_record(&saved)))
        }
        .await;

        // Recheck the original permission and key namespace before releasing
        // either a receipt or any conclusion about the supplied key.
        let recheck_authority = async {
            let current = self
                .authority
                .control_receipt_authority(context, credential, &owner)
                .await?;
            if authority != current {
                return Err(CommandLedgerError::NotFound.into());
            }
            Ok::<(), CommandAdmissionError>(())
        };
        let recheck_resource = access.current_read_snapshot(&allowed, &target, capability);
        let current = if matches!(
            context.credential_source,
            CredentialSource::Independent { .. }
        ) {
            // A direct credential can be revoked while the resource read waits.
            let current = recheck_resource.await?;
            recheck_authority.await?;
            current
        } else {
            recheck_authority.await?;
            recheck_resource.await?
        };
        if current
            .lineage
            .agent
            .as_ref()
            .is_none_or(|current| current.created_at != agent.created_at)
        {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok(observed?)
    }
}
