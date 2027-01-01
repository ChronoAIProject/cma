//! What command admission, control and reading ask of a store.

use async_trait::async_trait;
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::{
        agent_io::{
            command_capability, AdmittedAgentCommand, AdmittedInterruptingMessage,
            AdmittedQueuedInterrupt, AdmittedTargetedControl, AgentActor,
            AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope, AgentCommandSource,
            AgentOwner, AgentSourceKind, CommandLedgerError, CommandReservation,
            CommandReservationResult, DirectAuthorityConfirmation, DirectAuthorityCurrentCheck,
            InterruptingMessageReservation, QueuedCancellationOutcome,
            QueuedCancellationReservation, QueuedInputOutcome, QueuedInputReservation,
            QueuedInterruptReservation, ReceiptSnapshotRead, TargetedControlInspection,
            TargetedControlReservation, AGENT_IO_SCHEMA_VERSION,
        },
        store::Page,
    },
    AgentId, SubjectId,
};

mod memory;

#[async_trait]
pub trait AgentCommandStore: Send + Sync {
    /// One transaction admits cancellation and its prioritized new response.
    async fn reserve_interrupting_message(
        &self,
        _request: InterruptingMessageReservation,
    ) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomically cancel an exact unbound response and retain its effect receipt.
    /// Older stores cannot claim that a cancellation was applied.
    async fn cancel_queued_response(
        &self,
        _request: QueuedCancellationReservation,
    ) -> Result<QueuedCancellationOutcome, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    async fn edit_queued_input(
        &self,
        _request: QueuedInputReservation,
    ) -> Result<QueuedInputOutcome, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }
    async fn list_queued_inputs(
        &self,
        _agent_id: &AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    fn supports_queued_interrupt(&self) -> bool {
        false
    }

    /// Atomically consume the exact queued input and reserve its interruption
    /// and priority successor. Replays must verify all three records.
    async fn reserve_queued_interrupt(
        &self,
        _request: QueuedInterruptReservation,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomic explicit-target admission; older store compositions fail closed.
    async fn reserve_targeted_control(
        &self,
        _request: TargetedControlReservation,
    ) -> Result<AdmittedTargetedControl, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Recover an exact targeted receipt under a fresh mutation observation.
    /// This never creates work and still fences current resource authority.
    async fn lookup_targeted_control(
        &self,
        _request: TargetedControlReservation,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Recover an existing receipt, or prove an absent original intent is stale.
    /// Older stores retain lookup semantics and cannot manufacture refusal proof.
    async fn inspect_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<TargetedControlInspection, CommandLedgerError> {
        Ok(match self.lookup_targeted_control(request).await? {
            Some(existing) => TargetedControlInspection::Existing(Box::new(existing)),
            None => TargetedControlInspection::Missing,
        })
    }

    /// Read the command and its explicit-control binding in one storage read.
    async fn read_control_receipt(
        &self,
        _scope: &str,
        _key_sha256: &str,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Read the permanent scope/key index without reserving, changing queue
    /// order or creating a receipt. Unsupported older compositions fail closed.
    async fn get_admitted_command(
        &self,
        _scope: &str,
        _key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Persistence-only permanent external-event lookup. The service must prove
    /// current binding and conversation access before exposing the payload.
    async fn get_external_event_command(
        &self,
        _key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomically deduplicate, assign a per-Agent order, check the bounded queue
    /// and retain the receipt. No TTL may silently make an old key reusable.
    /// `KnownAborted` proves an acknowledged pre-commit abort and permits a
    /// bounded refresh. A generic `Conflict` is lookup-only. An uncertain commit must
    /// return `Unavailable` so callers retain the original key for recovery.
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError>;

    /// Reserve the one command a Guild launch grant admits. In the same
    /// transaction the store must read the grant and its share again, refuse
    /// unless the grant still covers the share and has not expired on the
    /// store's own clock, advance the grant's admission fence, and record
    /// the use: one for a run key, one unsettled for a share. A store that
    /// cannot do all of that admits nothing. No other reservation may accept
    /// a command that names a launch grant as its authority.
    async fn reserve_guild_launch(
        &self,
        _request: CommandReservation,
        _admission: &layer2_core::guild_shares::launch::GuildLaunchAdmission,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Unpinned append only. A store may validate same-turn progress against
    /// this authorized observation inside the transaction or stay strict.
    async fn reserve_retained_append(
        &self,
        request: CommandReservation,
        _observed: &layer2_core::sandbox::Agent,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_command(request).await
    }

    /// Reserve fresh input only under the captured Sandbox operation fence.
    /// Zero denotes an absent lease. Matching durable receipts still replay.
    async fn reserve_command_at_sandbox_fence(
        &self,
        _request: CommandReservation,
        _expected_fence: u64,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Persistence only; the calling service must authorize every status read.
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    /// The review disposition belongs to the exact observed record revision.
    async fn get_command_for_read(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError> {
        Ok(self.get_command(id).await?.map(|command| (command, false)))
    }

    /// Co-located ledgers may capture the record with the current resource.
    /// The service must still check standing, ownership, ancestry and receipt.
    fn receipt_snapshot<'a>(
        &'a self,
        _agent: &'a AgentId,
        _id: &'a AgentCommandId,
    ) -> Option<ReceiptSnapshotRead<'a>> {
        None
    }

    /// Read one owner-scoped page of parked response commands from the ledger.
    async fn command_review_page(
        &self,
        _agent: &AgentId,
        _owner: &SubjectId,
        _after: u64,
        _limit: usize,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Detect an existing mismatch before opening replay. Output reads must
    /// independently verify the binding in their own capture.
    async fn response_source_matches(
        &self,
        _command: &AdmittedAgentCommand,
    ) -> Result<bool, CommandLedgerError> {
        Ok(true)
    }

    /// Persistence-only exact dispatch lookup. Duplicate operation bindings are corrupt.
    async fn get_operation_command(
        &self,
        _agent_id: &AgentId,
        _operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Resolve the response index only. The service authorizes the associated
    /// resource before exposing any command/response status or receipt.
    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    /// Whether this command store shares durability with `operation_claims` and
    /// can atomically check and insert a fresh outer claim inside `reserve_command`.
    fn supports_folded_outer_claim(&self) -> bool {
        false
    }

    /// Single-transaction personal-owner command reservation folding lineage,
    /// policy absence, account-deletion standing, outer claim insert, and
    /// command reservation into one snapshot transaction.
    async fn reserve_direct_personal_command(
        &self,
        _request: DirectPersonalCommandRequest,
    ) -> Result<DirectPersonalCommandOutcome, CommandLedgerError> {
        Ok(DirectPersonalCommandOutcome::Fallback)
    }
}

/// Inputs for single-transaction personal-owner command reservation.
pub struct DirectPersonalCommandRequest {
    pub caller: layer2_core::Caller,
    pub actor: AgentActor,
    pub source_kind: AgentSourceKind,
    pub agent_id: AgentId,
    pub command: AgentCommand,
    pub command_id: AgentCommandId,
    pub response_id: Option<AgentResponseId>,
    pub request_fingerprint: String,
    pub authorization: AgentAuthorizationRevision,
    pub key_sha256: String,
    pub admitted_at: String,
    pub queue_deadline: String,
    pub queue_capacity: u16,
    pub authority_deadline: Option<tokio::time::Instant>,
    pub claim: layer2_core::OperationClaim,
    pub outcome: Vec<u8>,
    pub confirm_authority: std::sync::Mutex<Option<DirectAuthorityConfirmation>>,
    pub authority_is_current: DirectAuthorityCurrentCheck,
}

impl DirectPersonalCommandRequest {
    pub fn scope(&self) -> String {
        self.authorization
            .idempotency_scope(&self.agent_id, self.command.kind())
    }

    pub fn authority_is_live(&self) -> bool {
        self.authority_deadline
            .is_none_or(|deadline| tokio::time::Instant::now() < deadline)
            && (self.authority_is_current)()
    }

    pub fn build_reservation(
        &self,
        agent: &layer2_core::sandbox::Agent,
        parent: &layer2_core::sandbox::Sandbox,
    ) -> Result<CommandReservation, CommandLedgerError> {
        let target = layer2_core::resource_access::ResourceTarget::Agent {
            agent_id: self.agent_id.clone(),
        };
        let capability = command_capability(&self.command);
        let decision =
            layer2_core::resource_access::AccessDecision::personal(&self.caller, &parent.owner);
        decision
            .require(capability)
            .map_err(|_| CommandLedgerError::NotFound)?;
        let owner = AgentOwner::Person {
            subject: parent.owner.clone(),
        };
        let command_ref = self.command_id.to_string();
        let audit = layer2_core::resource_access::ResourceAuthorizationAudit {
            target,
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            owner: owner.clone(),
            actor: self.actor.clone(),
            policy_revision: 0,
            capability,
            captured_at: layer2_core::now_rfc3339(),
            observations: decision.audit_observations().to_vec(),
        };
        Ok(CommandReservation {
            binding: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: self.command_id.clone(),
                agent_id: agent.id.clone(),
                owner,
                actor: self.actor.clone(),
                source: AgentCommandSource {
                    kind: self.source_kind,
                    reference: command_ref.clone(),
                },
                correlation_id: command_ref,
                request_fingerprint: self.request_fingerprint.clone(),
                authorization: self.authorization.clone(),
                command: self.command.clone(),
            },
            key_sha256: self.key_sha256.clone(),
            response_id: self.response_id.clone(),
            admitted_at: self.admitted_at.clone(),
            queue_deadline: self.queue_deadline.clone(),
            queue_capacity: self.queue_capacity,
            expected_agent_revision: agent.revision,
            parent: layer2_core::sandbox::store::SandboxMutationGuard::capture(parent),
            policy: layer2_core::resource_access::ResourcePolicyFence {
                sandbox_id: parent.id.clone(),
                sandbox_created_at: parent.created_at.clone(),
                policy_revision: 0,
            },
            authority_deadline: self.authority_deadline,
            admission_audit: Some(audit),
        }
        .with_admission_queue_deadline(agent))
    }
}

/// Outcome of single-transaction personal-owner command reservation.
pub enum DirectPersonalCommandOutcome {
    Committed(Box<AdmittedAgentCommand>),
    AccountDeletionInProgress,
    Fallback,
}
