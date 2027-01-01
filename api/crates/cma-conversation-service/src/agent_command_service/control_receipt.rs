use super::{
    admission_rules::same_authority,
    caller_rules::{read_end, receipt_credential, rechecks_authority_last, ReadEnd},
    reading_rules::{
        admitted_before_agent, readable_receipt, same_agent_creation, same_intent, same_key,
        same_receipt_holder, Key, ReceiptHolder,
    },
    record::{
        actor, authority as authority_view, credential as credential_kind, holder, known, left,
        moment,
    },
    *,
};
use tokio::time::Instant;

impl AgentCommandService {
    /// An absent retained receipt carries no admission or refusal evidence.
    // formal: core — Read a control receipt before the first of the two deadlines. | Tokio clock | The end is measured after the read, so a late answer is never returned. Also decided by agent_command_service::caller_rules::first_end. | agent_command_service::caller_rules::read_end
    pub async fn observe_control_receipt(
        &self,
        context: &CallerContext,
        credential: &str,
        intent: TargetedControlSubmission,
        deadline: Instant,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        let credential_deadline = context.credential_deadline();
        let end = earlier(credential_deadline, Some(deadline)).unwrap_or(deadline);
        let result =
            tokio::time::timeout_at(end, self.read_control_receipt(context, credential, intent))
                .await;
        let now = Instant::now();
        match read_end(
            credential_deadline.map(|expiry| left(expiry, now)),
            left(end, now),
        ) {
            ReadEnd::Expired => Err(ResourceAccessError::Access(AccessError::NotFound).into()),
            ReadEnd::Late => Err(CommandLedgerError::Unavailable.into()),
            ReadEnd::InTime => result.map_err(|_| CommandLedgerError::Unavailable)?,
        }
    }

    // formal: core — Return the receipt of one Stop to the caller who sent it. | ResourceAccessService and AgentCommandStore | Every conclusion about the key is held back until the authority and the resource were checked again. A direct credential is checked last. Also decided by agent_command_service::reading_rules::readable_receipt, agent_command_service::caller_rules::known_caller, agent_command_service::caller_rules::receipt_credential, agent_command_service::reading_rules::same_key, agent_command_service::reading_rules::same_intent, agent_command_service::reading_rules::admitted_before_agent, agent_command_service::admission_rules::same_authority, agent_command_service::caller_rules::rechecks_authority_last, agent_command_service::reading_rules::same_agent_creation. | agent_command_service::reading_rules::same_receipt_holder
    async fn read_control_receipt(
        &self,
        context: &CallerContext,
        credential: &str,
        intent: TargetedControlSubmission,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        if !readable_receipt(work(&intent.command)) {
            return Err(CommandLedgerError::Invalid.into());
        }
        if !known(context) {
            return Err(ResourceAccessError::Access(AccessError::NotFound).into());
        }
        if !receipt_credential(credential_kind(&context.credential_source)) {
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
            if !same_key(
                Key {
                    scope: &saved.record.scope(),
                    digest: &saved.record.key_sha256,
                },
                Key {
                    scope: &scope,
                    digest: &key,
                },
            ) {
                return Err(CommandLedgerError::Corrupt);
            }
            if !same_receipt_holder(
                ReceiptHolder {
                    holder: holder(&envelope.agent_id, &envelope.owner),
                    actor: actor(&envelope.actor),
                    agent_created_at: &saved.binding.agent_created_at,
                },
                ReceiptHolder {
                    holder: holder(&intent.agent_id, &owner),
                    actor: actor(&context.actor),
                    agent_created_at: &agent.created_at,
                },
            ) {
                return Err(CommandLedgerError::NotFound);
            }
            saved.binding.validate(&saved.record)?;
            if !same_intent(&saved.binding.request_fingerprint, &fingerprint) {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            let source = self
                .store
                .get_command(&saved.binding.response_command_id)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            saved.binding.validate_response(&saved.record, &source)?;
            if admitted_before_agent(
                moment(&source.receipt.admitted_at).ok_or(CommandLedgerError::Corrupt)?,
                moment(&agent.created_at).ok_or(CommandLedgerError::Corrupt)?,
            ) {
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
            if !same_authority(authority_view(&authority), authority_view(&current)) {
                return Err(CommandLedgerError::NotFound.into());
            }
            Ok::<(), CommandAdmissionError>(())
        };
        let recheck_resource = access.current_read_snapshot(&allowed, &target, capability);
        let current = if rechecks_authority_last(credential_kind(&context.credential_source)) {
            // A direct credential can be revoked while the resource read waits.
            let current = recheck_resource.await?;
            recheck_authority.await?;
            current
        } else {
            recheck_authority.await?;
            recheck_resource.await?
        };
        if !same_agent_creation(
            current
                .lineage
                .agent
                .as_ref()
                .map(|current| current.created_at.as_str()),
            &agent.created_at,
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok(observed?)
    }
}
