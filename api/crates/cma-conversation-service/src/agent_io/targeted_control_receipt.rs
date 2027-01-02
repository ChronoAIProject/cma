use crate::{
    command_status_rules::command_receipt_identity,
    receipt_rules::{
        ControlReceiptCredential, ControlReceiptWindow, control_receipt_command, control_receipt_credential,
        control_receipt_window, ControlReceiptIdentity, ControlReceiptKey, control_receipt_authority,
        control_receipt_identity, control_receipt_key,
    },
};
use layer2_core::{
    resource_access::{AccessError, CallerContext, ResourceAccessError, ResourceTarget},
    sandbox::agent_io::{
        AgentCommandService, CommandAdmissionError, CommandLedgerError,
        TargetedControlStatusView, TargetedControlSubmission, command_key_digest,
    },
};
use tokio::time::Instant;
use crate::external_event_read_policy::retained_event_record;
use crate::replay_identity::replay_time;

pub struct TargetedControlReceiptReader<'a>(&'a AgentCommandService);

impl<'a> TargetedControlReceiptReader<'a> {
    // formal: no decision — Borrow the installed command receipt service.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands)
    }

    /// An absent retained receipt carries no admission or refusal evidence.
    // formal: core — Keep the first authority deadline, shared timeout and exact completed answer. | crate::receipt_rules::control_receipt_window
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
        match control_receipt_window(
            credential_deadline.map(|expiry| expiry.saturating_duration_since(now).as_nanos()),
            end.saturating_duration_since(now).as_nanos(),
            result,
        ) {
            ControlReceiptWindow::CredentialExpired =>
                Err(ResourceAccessError::Access(AccessError::NotFound).into()),
            ControlReceiptWindow::DeadlineElapsed => Err(CommandLedgerError::Unavailable.into()),
            ControlReceiptWindow::InTime(receipt) => receipt,
        }
    }

    // formal: core — Require the checked receipt command, caller, key and identity in order. Recheck credential and resource in the selected order before releasing the saved answer. | crate::receipt_rules::control_receipt_credential
    async fn read_control_receipt(
        &self,
        context: &CallerContext,
        credential: &str,
        intent: TargetedControlSubmission,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        if !control_receipt_command(intent.command.kind()) {
            return Err(CommandLedgerError::Invalid.into());
        }
        let plan = control_receipt_credential(
            context.validate_principal(), &context.actor, &context.credential_source,
        );
        if plan == ControlReceiptCredential::Refused {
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
        let access = self.0.targeted_control_receipt_effects();
        let allowed = access.authorize(context, credential, &target).await?;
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
        let authority = access.authority(context, credential, &owner).await?;
        let scope = authority.idempotency_scope(&intent.agent_id, intent.command.kind());
        let observed = async {
            let Ok(saved) = retained_event_record(access.receipt(&scope, &key).await?) else {
                return Ok(None);
            };
            let envelope = &saved.record.receipt.envelope;
            if !control_receipt_key(
                ControlReceiptKey { scope: &saved.record.scope(), digest: &saved.record.key_sha256 },
                ControlReceiptKey { scope: &scope, digest: &key },
            ) {
                return Err(CommandLedgerError::Corrupt);
            }
            if !control_receipt_identity(
                ControlReceiptIdentity {
                    owner: &envelope.owner, actor: &envelope.actor,
                    agent: envelope.agent_id.as_str(), created: &saved.binding.agent_created_at,
                },
                ControlReceiptIdentity {
                    owner: &owner, actor: &context.actor,
                    agent: intent.agent_id.as_str(), created: &agent.created_at,
                },
            ) {
                return Err(CommandLedgerError::NotFound);
            }
            saved.binding.validate(&saved.record)?;
            if !command_receipt_identity(&fingerprint, Some(&saved.binding.request_fingerprint)) {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            let source = access
                .command(&saved.binding.response_command_id)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            saved.binding.validate_response(&saved.record, &source)?;
            let parse = |value: &str| {
                time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
                    .map(|timestamp| timestamp.unix_timestamp_nanos())
                    .map_err(|_| CommandLedgerError::Corrupt)
            };
            if !replay_time(parse(&source.receipt.admitted_at)?, parse(&agent.created_at)?) {
                return Err(CommandLedgerError::NotFound);
            }
            Ok(Some(access.view(&saved)))
        }
        .await;

        // Recheck the original permission and key namespace before releasing
        // either a receipt or any conclusion about the supplied key.
        let recheck_authority = async {
            let current = access.authority(context, credential, &owner).await?;
            if !control_receipt_authority(&authority, &current) {
                return Err(CommandLedgerError::NotFound.into());
            }
            Ok::<(), CommandAdmissionError>(())
        };
        let recheck_resource = access.current(&allowed, &target);
        let current = if plan == ControlReceiptCredential::ResourceFirst {
            // A direct credential can be revoked while the resource read waits.
            let current = recheck_resource.await?;
            recheck_authority.await?;
            current
        } else {
            recheck_authority.await?;
            recheck_resource.await?
        };
        if !command_receipt_identity(
            &agent.created_at,
            current.lineage.agent.as_ref().map(|current| current.created_at.as_str()),
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        Ok(observed?)
    }
}
