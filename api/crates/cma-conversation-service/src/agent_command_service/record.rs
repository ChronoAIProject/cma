//! Read from callers, commands and receipts the values that the command rules compare.

use super::{
    admission_rules::{Authority, Decision, Owner, Policy, Predecessor, StoreEnd, Work},
    caller_rules::{first_end, known_caller, Caller, Credential, Ends, FirstEnd, Interface},
    queue_rules::{opens_response, EditScope},
    reading_rules::{Actor, Holder, Response},
    refresh_rules::{AgentState, Order, ParentState},
    replay_rules::Dispatched,
    AccessError, AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision, AgentCommand,
    AgentId, AgentInputOrder, AgentOwner, AgentSourceKind, AuthorizedResource, CallerContext,
    CommandAdmissionError, CommandLedgerError, CommandReceiptView, CommandReservation,
    CommandReservationResult, CommandSubmissionSource, ResourceAccessError, TargetedControlError,
};
use layer2_core::{
    resource_access::{CredentialSource, ResourceAccessStoreError, ResourcePolicyFence},
    sandbox::{
        agent_io::{AgentEventKind, AgentMessageRole, CommandDispatch},
        binding::BindingConversationAuthority,
        model_credit::Checkpoint,
        Agent, AgentApprovalDecision, AgentReadError, AgentStatus, FirstMessageDelivery,
        RuntimeBinding, SandboxStatus,
    },
};
use tokio::time::Instant;

// formal: core — Ask whether the caller is a valid principal with an ordinary subject. | Access context of cma-access | Forward the checked principal and its original subject. | agent_command_service::caller_rules::known_caller
pub(super) fn known(context: &CallerContext) -> bool {
    known_caller(
        context.validate_principal(),
        context
            .actor
            .ordinary_subject()
            .map(|subject| subject.as_str()),
    )
}

// formal: blocked — Name the kind of a caller. | Resource actor of cma-types | Triggers and channels have one common name, a delegated API client has its own. | command_record_names::every_caller_has_its_name
pub(super) fn caller(actor: &AgentActor) -> Caller {
    match actor {
        AgentActor::Human { .. } => Caller::Human,
        AgentActor::Api {
            delegation_id: None,
            ..
        } => Caller::Api,
        AgentActor::Api { .. } => Caller::DelegatedApi,
        AgentActor::Trigger { .. } | AgentActor::Channel { .. } => Caller::Other,
    }
}

// formal: no decision — Name the source of a credential one by one.
pub(super) fn credential(source: &CredentialSource) -> Credential {
    match source {
        CredentialSource::Retained => Credential::Retained,
        CredentialSource::Delegated { .. } => Credential::Delegated,
        CredentialSource::Binding => Credential::Binding,
        CredentialSource::Independent { .. } => Credential::Independent,
        CredentialSource::IdentityProxy { .. } => Credential::IdentityProxy,
        CredentialSource::RequestBoundRead { .. } => Credential::RequestBoundRead,
    }
}

// formal: no decision — Name the interface of a submission in the stored form.
pub(super) fn source_kind(source: CommandSubmissionSource) -> AgentSourceKind {
    match source {
        CommandSubmissionSource::UserInterface => AgentSourceKind::UserInterface,
        CommandSubmissionSource::Api => AgentSourceKind::Api,
    }
}

// formal: no decision — Name the interface of a stored source one by one.
pub(super) fn interface(source: AgentSourceKind) -> Interface {
    match source {
        AgentSourceKind::UserInterface => Interface::UserInterface,
        AgentSourceKind::Api => Interface::Api,
        AgentSourceKind::Trigger => Interface::Trigger,
        AgentSourceKind::Onboarding => Interface::Onboarding,
        AgentSourceKind::Channel => Interface::Channel,
    }
}

// formal: no decision — Name a command and the decision of an answer one by one.
pub(super) fn work(command: &AgentCommand) -> Work {
    match command {
        AgentCommand::Message { .. } => Work::Message,
        AgentCommand::Steer { .. } => Work::Steer,
        AgentCommand::Interrupt => Work::Interrupt,
        AgentCommand::AnswerApproval { decision, .. } => Work::Answer(match decision {
            AgentApprovalDecision::Allow => Decision::Allow,
            AgentApprovalDecision::Deny => Decision::Deny,
            AgentApprovalDecision::Abort => Decision::Abort,
        }),
    }
}

// formal: no decision — Name the order of a message one by one. Any other command has none.
pub(super) fn order(command: &AgentCommand) -> Option<Order> {
    match command {
        AgentCommand::Message { order, .. } => Some(match order {
            AgentInputOrder::Append => Order::Append,
            AgentInputOrder::AfterTurn { .. } => Order::AfterTurn,
            AgentInputOrder::AfterLatestTurn { .. } => Order::AfterLatestTurn,
            AgentInputOrder::InterruptAfterTurn { .. } => Order::InterruptAfterTurn,
        }),
        AgentCommand::Steer { .. }
        | AgentCommand::Interrupt
        | AgentCommand::AnswerApproval { .. } => None,
    }
}

// formal: no decision — Borrow the kind and the subject of an owner.
pub(super) fn owner(owner: &AgentOwner) -> Owner<'_> {
    match owner {
        AgentOwner::Person { subject } => Owner {
            person: true,
            subject: subject.as_str(),
        },
        AgentOwner::Organization { subject } => Owner {
            person: false,
            subject: subject.as_str(),
        },
    }
}

// formal: no decision — Borrow every field of an actor under its own name.
pub(super) fn actor(actor: &AgentActor) -> Actor<'_> {
    match actor {
        AgentActor::Human { subject } => Actor::Human {
            subject: subject.as_str(),
        },
        AgentActor::Api {
            subject,
            delegation_id,
        } => Actor::Api {
            subject: subject.as_str(),
            delegation: delegation_id.as_deref(),
        },
        AgentActor::Trigger { subject, launch_id } => Actor::Trigger {
            subject: subject.as_str(),
            launch: launch_id.as_str(),
        },
        AgentActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        } => Actor::Channel {
            bridge: bridge_id,
            grant: grant_id,
            platform,
            chat: chat_id,
            sender: sender_id,
        },
    }
}

// formal: no decision — Borrow the four values of an authority.
pub(super) fn authority(revision: &AgentAuthorizationRevision) -> Authority<'_> {
    let AgentAuthorizationRevision {
        authority_id,
        policy_revision,
        grant_revision,
        replay_principal,
    } = revision;
    Authority {
        id: authority_id,
        policy_revision: *policy_revision,
        grant_revision: *grant_revision,
        replay_principal: replay_principal.as_deref(),
    }
}

// formal: no decision — Borrow the three values of an observed policy.
pub(super) fn policy(fence: &ResourcePolicyFence) -> Policy<'_> {
    let ResourcePolicyFence {
        sandbox_id,
        sandbox_created_at,
        policy_revision,
    } = fence;
    Policy {
        sandbox: sandbox_id.as_str(),
        sandbox_created_at,
        revision: *policy_revision,
    }
}

// formal: no decision — Read the revision of a binding.
pub(super) fn binding_revision(proof: Option<&BindingConversationAuthority>) -> Option<u64> {
    proof.map(|proof| proof.binding.revision)
}

// formal: blocked — Name a refusal of the store by what it says about the command. | Ledger error of its owner | A lost answer, a conflict and a known abort have their own names. Damage and a busy control say nothing. | command_record_names::every_store_answer_has_its_name
pub(super) fn refusal_end(error: &CommandLedgerError) -> StoreEnd {
    match error {
        CommandLedgerError::KnownAborted => StoreEnd::KnownAborted,
        CommandLedgerError::Conflict => StoreEnd::Conflict,
        CommandLedgerError::Unavailable => StoreEnd::Unavailable,
        CommandLedgerError::Corrupt | CommandLedgerError::ControlBusy => StoreEnd::Undecided,
        CommandLedgerError::Budget(_)
        | CommandLedgerError::OwnerBudgetExhausted { .. }
        | CommandLedgerError::AdmissionPaused
        | CommandLedgerError::ApprovalRequiresExternalCaller
        | CommandLedgerError::SessionCapacityUnavailable
        | CommandLedgerError::Invalid
        | CommandLedgerError::NotFound
        | CommandLedgerError::IdempotencyConflict
        | CommandLedgerError::StaleClaim
        | CommandLedgerError::NotAdmissible
        | CommandLedgerError::QueueFull => StoreEnd::Refused,
    }
}

// formal: blocked — Name a refused control by the refusal of the store. | Control error of this service | Every refusal that did not come from the store has one common name. | command_record_names::only_a_store_refusal_of_a_control_is_named
pub(super) fn control_end(error: &TargetedControlError) -> StoreEnd {
    match error {
        TargetedControlError::Admission(CommandAdmissionError::Ledger(refusal)) => {
            refusal_end(refusal)
        }
        TargetedControlError::Admission(_)
        | TargetedControlError::CapabilityUnsupported
        | TargetedControlError::NotAdmitted => StoreEnd::Refused,
    }
}

// formal: blocked — Say whether a refused edit is logged as a conflict. | Ledger error of its owner | A conflict, a stale claim and a command that is not admissible are logged. The answer is not changed. | command_record_names::only_a_conflicting_edit_is_logged
pub(super) fn edit_conflict(error: &CommandLedgerError) -> bool {
    matches!(
        error,
        CommandLedgerError::Conflict
            | CommandLedgerError::StaleClaim
            | CommandLedgerError::NotAdmissible
    )
}

// formal: blocked — Name a shared response record that could not be read. | Read error of Layer 2 | Only an absent record is reported as not found. Every other failure is unavailable. | command_record_names::only_an_absent_record_is_not_found
pub(super) fn unread(error: &AgentReadError) -> CommandLedgerError {
    if matches!(error, AgentReadError::NotFound) {
        CommandLedgerError::NotFound
    } else {
        CommandLedgerError::Unavailable
    }
}

// formal: blocked — Compare every field of two money checkpoints. | Checkpoint of the funding authority | One different field makes another checkpoint. | command_record_names::a_checkpoint_is_the_same_only_in_every_field
pub(super) fn same_checkpoint(left: &Checkpoint, right: &Checkpoint) -> bool {
    left == right
}

// formal: no decision — Name a created and an existing command one by one, and a refusal by its owner.
pub(super) fn store_end(result: &Result<CommandReservationResult, CommandLedgerError>) -> StoreEnd {
    match result {
        Ok(CommandReservationResult::Created(_)) => StoreEnd::Created,
        Ok(CommandReservationResult::Existing(_)) => StoreEnd::Existing,
        Err(error) => refusal_end(error),
    }
}

// formal: no decision — Name the three answers to the question for an earlier turn one by one.
pub(super) fn predecessor<T, E>(answer: &Result<Option<T>, E>) -> Predecessor {
    match answer {
        Ok(None) => Predecessor::Absent,
        Ok(Some(_)) => Predecessor::Turn,
        Err(_) => Predecessor::Refused,
    }
}

// formal: blocked — Name the state of an Agent for a repeated admission. | Agent status of Sandbox Domain | Only a ready, a working and a waiting Agent have their own names. | command_record_names::every_agent_state_has_its_name
pub(super) fn agent_state(status: AgentStatus) -> AgentState {
    match status {
        AgentStatus::Ready => AgentState::Ready,
        AgentStatus::Working => AgentState::Working,
        AgentStatus::WaitingApproval => AgentState::WaitingApproval,
        AgentStatus::Starting
        | AgentStatus::Paused
        | AgentStatus::Stopping
        | AgentStatus::Stopped
        | AgentStatus::Restarting
        | AgentStatus::Deleting
        | AgentStatus::Failed
        | AgentStatus::Deleted => AgentState::Other,
    }
}

// formal: blocked — Name the state of a Sandbox for a repeated admission. | Sandbox status of Sandbox Domain | Only an active Sandbox has its own name. | command_record_names::only_an_active_sandbox_is_named
pub(super) fn parent_state(status: SandboxStatus) -> ParentState {
    if status == SandboxStatus::Active {
        ParentState::Active
    } else {
        ParentState::Other
    }
}

// formal: blocked — Say whether the runtime of a Sandbox has named its boot. | Text trimming of the standard library | A missing, an empty and a blank name are no name. | command_record_names::a_blank_boot_is_no_boot
pub(super) fn booted(runtime: Option<&RuntimeBinding>) -> bool {
    runtime.is_some_and(|runtime| {
        runtime
            .boot_id
            .as_ref()
            .is_some_and(|boot| !boot.trim().is_empty())
    })
}

// formal: blocked — Say whether the first message of an Agent still waits. | First message state of Sandbox Domain | Every later state has left the queue. | command_record_names::only_a_queued_first_message_waits
pub(super) fn first_message_waits(state: FirstMessageDelivery) -> bool {
    state == FirstMessageDelivery::Queued
}

// formal: blocked — Say whether an entry is a message that a person sent. | Agent event of Layer 2 | A message of the Agent and every other event are left out. | command_record_names::only_a_user_message_is_looked_up
pub(super) fn user_message(kind: Option<&AgentEventKind>) -> bool {
    matches!(
        kind,
        Some(AgentEventKind::Message {
            role: AgentMessageRole::User,
            ..
        })
    )
}

// formal: blocked — Say whether the release check was interrupted in the store. | Resource access errors of their owners | Only an unavailable policy store is asked once more. | command_record_names::only_an_interrupted_release_is_repeated
pub(super) fn release_interrupted(result: &Result<(), ResourceAccessError>) -> bool {
    matches!(
        result,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Unavailable
        ))
    )
}

// formal: blocked — Say whether a read has shown that its resource is absent or not permitted. | Errors of their owners | Every other failure is reported in the log before it is concealed. | command_record_names::only_an_absent_or_forbidden_resource_is_expected
pub(super) fn expected_absence(error: &CommandAdmissionError) -> bool {
    matches!(
        error,
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
            | CommandAdmissionError::Access(ResourceAccessError::Access(
                AccessError::NotFound | AccessError::Forbidden
            ))
    )
}

// formal: blocked — Compare every field of two receipt views. | Receipt view of Layer 2 | One different field makes two receipts. | command_record_names::a_receipt_view_is_the_same_only_in_every_field
pub(super) fn same_receipt_view(left: &CommandReceiptView, right: &CommandReceiptView) -> bool {
    left == right
}

// formal: no decision — Read a time text as nanoseconds since the epoch.
pub(super) fn moment(value: &str) -> Option<i128> {
    time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp_nanos)
}

// formal: no decision — Say how many nanoseconds are left until an end.
pub(super) fn left(end: Instant, now: Instant) -> u128 {
    end.saturating_duration_since(now).as_nanos()
}

// formal: core — Take the earlier of two optional ends. | tokio Instant | Measure exactly how long the left end comes after the right one. | agent_command_service::caller_rules::first_end
pub(super) fn earlier(one: Option<Instant>, other: Option<Instant>) -> Option<Instant> {
    let ends = match (one, other) {
        (None, None) => Ends::Open,
        (Some(_), None) => Ends::Left,
        (None, Some(_)) => Ends::Right,
        (Some(one), Some(other)) => Ends::Both {
            left_after_right: left(one, other),
        },
    };
    match first_end(ends) {
        FirstEnd::Open => None,
        FirstEnd::Left => one,
        FirstEnd::Right => other,
    }
}

// formal: no decision — Borrow an Agent identifier with its owner.
pub(super) fn holder<'a>(agent: &'a AgentId, held_by: &'a AgentOwner) -> Holder<'a> {
    Holder {
        agent: agent.as_str(),
        owner: owner(held_by),
    }
}

// formal: no decision — Borrow the response, holder and kind of one record.
pub(super) fn response(record: &AdmittedAgentCommand) -> Response<'_> {
    let envelope = &record.receipt.envelope;
    Response {
        id: record.receipt.response_id.as_ref().map(|id| id.as_str()),
        holder: holder(&envelope.agent_id, &envelope.owner),
        work: work(&envelope.command),
    }
}

// formal: no decision — Borrow one command with its dispatch and its claim.
pub(super) fn dispatched<'a>(
    record: &'a AdmittedAgentCommand,
    dispatch: &'a CommandDispatch,
) -> Dispatched<'a> {
    let envelope = &record.receipt.envelope;
    Dispatched {
        command: envelope.command_id.as_str(),
        holder: holder(&envelope.agent_id, &envelope.owner),
        work: work(&envelope.command),
        response: record.receipt.response_id.as_ref().map(|id| id.as_str()),
        target_turn: record.target_turn,
        claimed_command: dispatch.claim.command_id.as_str(),
        claimed_agent: dispatch.claim.agent_id.as_str(),
        operation: dispatch.operation_sequence,
        turn: dispatch.turn_sequence,
        fenced_at: &dispatch.fenced_at,
    }
}

// formal: no decision — Borrow the values that an edit must keep while it is repeated.
pub(super) fn edit_scope<'a>(
    agent: &'a Agent,
    workspace_created_at: Option<&'a str>,
    command: &'a CommandReservation,
) -> EditScope<'a> {
    EditScope {
        agent_created_at: &agent.created_at,
        workspace: agent.workspace_id.as_str(),
        workspace_created_at,
        worktree: agent.worktree_id.as_str(),
        runtime_generation: agent.conversation.runtime_generation,
        actor: actor(&command.envelope.actor),
        owner: owner(&command.envelope.owner),
        authority: authority(&command.envelope.authorization),
        policy: policy(&command.policy),
    }
}

// formal: blocked — Compare the runtime, the binding, the shares and the capabilities of two observations. | Runtime, binding and access records of their owners | One different value makes another observation. | command_record_names::a_live_scope_is_the_same_only_in_every_value
pub(super) fn same_live_scope(
    first: (&AuthorizedResource, &CommandReservation),
    fresh: (&AuthorizedResource, &CommandReservation),
) -> bool {
    first.1.parent.runtime == fresh.1.parent.runtime
        && first.1.binding == fresh.1.binding
        && first.0.decision.share_revisions == fresh.0.decision.share_revisions
        && first
            .0
            .decision
            .capabilities()
            .eq(fresh.0.decision.capabilities())
}

// formal: blocked — Keep the later of two deadline texts. | String order of the standard library | The stored deadline texts of one length are compared as text. | command_record_names::the_later_deadline_text_is_kept
pub(super) fn later_deadline(current: String, original: String) -> String {
    if current < original {
        original
    } else {
        current
    }
}

// formal: core — Name a new response only for a message. | Random identifiers | Generate the identifier after the decision. | agent_command_service::queue_rules::opens_response
pub(super) fn new_response(command: &AgentCommand) -> Option<super::AgentResponseId> {
    opens_response(work(command)).then(super::AgentResponseId::generate)
}
