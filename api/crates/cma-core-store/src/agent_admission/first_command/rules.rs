//! Decide with which first command an Agent is admitted, and which stored evidence proves it.
use crate::agent_admission::rules::PromptPurpose;
use cma_conversation_types::sandbox::agent_io::AgentSourceKind;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What requested the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestOrigin {
    Trigger,
    Lifecycle,
    Other,
}

/// The first message of a request, and who asked for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FirstRequest<'a> {
    pub has_message: bool,
    pub origin: RequestOrigin,
    pub subject: Option<&'a str>,
    pub owner: &'a str,
}

/// How the first message of a new Agent becomes a command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionPath {
    NoFirstMessage,
    Trigger,
    Onboarding,
    NonLifecycle,
}

/// The first message names no trusted owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unattributed;

// Rule — A stored name counts only when it is exactly the expected one. A missing name never does.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures first_command_name_rule(stored, expected, same)))]
pub fn is_exactly(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

// Rule — A lifecycle request may bring a first message only in the name of the owner. A Trigger and every other request have their own path.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures first_command_path_rule(request, path)))]
pub fn admission_path(request: FirstRequest<'_>) -> Result<AdmissionPath, Unattributed> {
    if !request.has_message {
        return Ok(AdmissionPath::NoFirstMessage);
    }
    match request.origin {
        RequestOrigin::Trigger => Ok(AdmissionPath::Trigger),
        RequestOrigin::Other => Ok(AdmissionPath::NonLifecycle),
        RequestOrigin::Lifecycle => {
            if is_exactly(request.subject, request.owner) {
                Ok(AdmissionPath::Onboarding)
            } else {
                Err(Unattributed)
            }
        }
    }
}

// Rule — Only a Trigger and the onboarding bind their first message to the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(attaches => ensures first_command_binding_rule(path, attaches)))]
pub fn path_attaches(path: AdmissionPath) -> bool {
    match path {
        AdmissionPath::Trigger | AdmissionPath::Onboarding => true,
        AdmissionPath::NoFirstMessage | AdmissionPath::NonLifecycle => false,
    }
}

// Rule — Only a Starting Agent has a startup.
#[cfg_attr(verus_keep_ghost, verus_spec(starting => ensures first_command_starting_rule(status, starting)))]
pub fn agent_is_starting(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Starting)
}

// Rule — A startup is held only by the operation that starts an Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures first_command_operation_rule(kind, starts)))]
pub fn operation_starts_agent(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::StartAgent)
}

// Rule — The evidence is written only by the operation that was admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures first_command_fence_rule(stored, admitted, held)))]
pub fn startup_is_held(stored: u64, admitted: u64) -> bool {
    stored == admitted
}

/// Under which numbers a first command is reserved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservation {
    /// The fence that names the command and its response.
    pub fence: u64,
    /// The revision that the reservation compares with the stored policy.
    pub policy: u64,
    /// The revision that the authorization of the command names.
    pub authorized: u64,
    /// Whether the command waits until the Agent has started.
    pub waits: bool,
}

// Rule — The command of a startup is named by the original fence of its operation and waits for it. Every other first command is named by fence 1 and runs at once. Without a policy, the authorization names revision 1.
#[cfg_attr(verus_keep_ghost, verus_spec(reservation => ensures first_command_reservation_rule(startup, policy, reservation)))]
pub fn first_reservation(startup: Option<u64>, policy: Option<u64>) -> Reservation {
    let (fence, waits) = match startup {
        Some(fence) => (fence, true),
        None => (1, false),
    };
    let policy = match policy {
        Some(revision) => revision,
        None => 0,
    };
    Reservation {
        fence,
        policy,
        authorized: if policy == 0 { 1 } else { policy },
        waits,
    }
}

/// What the row of an Agent keeps about its first command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredEvidence {
    /// Whether the startup kept the input of the admission. An Agent admitted without one has no answer.
    pub same_input: Option<bool>,
    pub has_command: bool,
    pub has_hold: bool,
    pub has_input: bool,
}

/// What this evidence proves so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstEvidence {
    ChangedInput,
    UnexpectedFunding,
    NoCommand,
    Command,
}

// Rule — A startup keeps the input of its admission. Without a command it has neither an input nor a hold.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures first_command_evidence_rule(stored, evidence)))]
pub fn first_evidence(stored: StoredEvidence) -> FirstEvidence {
    if let Some(false) = stored.same_input {
        return FirstEvidence::ChangedInput;
    }
    if stored.has_command {
        return FirstEvidence::Command;
    }
    if stored.has_hold || stored.has_input {
        FirstEvidence::UnexpectedFunding
    } else {
        FirstEvidence::NoCommand
    }
}

/// The purpose of a first message as the admitted input stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredPurpose {
    Missing,
    Null,
    Named(PromptPurpose),
    /// Another text or another type.
    Other,
}

/// The admitted input beside the first message that the Agent kept.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct KeptMessage<'a> {
    pub admitted_purpose: StoredPurpose,
    pub purpose: Option<PromptPurpose>,
    pub admitted_payload: Option<&'a str>,
    pub payload: &'a str,
    pub admitted_desktop: Option<bool>,
    pub desktop: bool,
}

// Rule — A first message that the Agent still keeps has the purpose, the payload and the desktop choice of its admission. A message without a purpose needs the stored null, and a missing or unknown purpose never counts.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures first_command_message_rule(kept, same)))]
pub fn message_is_admitted(kept: KeptMessage<'_>) -> bool {
    let purpose = match (kept.admitted_purpose, kept.purpose) {
        (StoredPurpose::Null, None) => true,
        (StoredPurpose::Named(PromptPurpose::Setup), Some(PromptPurpose::Setup)) => true,
        (StoredPurpose::Named(PromptPurpose::Task), Some(PromptPurpose::Task)) => true,
        _ => false,
    };
    let desktop = match kept.admitted_desktop {
        Some(desktop) => desktop == kept.desktop,
        None => false,
    };
    purpose && is_exactly(kept.admitted_payload, kept.payload) && desktop
}

/// The first message that the Agent kept for a command of its owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnMessage {
    pub is_bound: bool,
    pub is_command: bool,
}

/// What the binding of a first message agrees with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundMessage {
    pub agent: bool,
    pub command: bool,
    pub receipt: bool,
}

/// Who sent the first command, with the evidence that this sender needs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CommandSource<'a> {
    Owner {
        reference: &'a str,
        subject: Option<&'a str>,
        owner: &'a str,
        message: Option<OwnMessage>,
    },
    Bound(Option<BoundMessage>),
    Other,
}

// Rule — The owner sends a first command through its own startup and without a binding. A Trigger and the onboarding need their exact binding, and nobody else sends one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures first_command_source_rule(source, operation, admitted)))]
pub fn source_is_admitted(source: CommandSource<'_>, operation: &str) -> bool {
    match source {
        CommandSource::Owner {
            reference,
            subject,
            owner,
            message,
        } => {
            let kept = match message {
                Some(message) => !message.is_bound && message.is_command,
                None => true,
            };
            reference == operation && is_exactly(subject, owner) && kept
        }
        CommandSource::Bound(Some(binding)) => binding.agent && binding.command && binding.receipt,
        CommandSource::Bound(None) | CommandSource::Other => false,
    }
}

/// The stored command beside the receipt and the startup that the Agent names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredCommand<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub names_operation: bool,
    /// Each pair holds the value of the receipt and the expected one.
    pub command: (&'a str, &'a str),
    pub response: (Option<&'a str>, &'a str),
    pub agent: (&'a str, &'a str),
    pub same_receipt: bool,
    pub source: CommandSource<'a>,
}

// Rule — A first command counts only with a numbered operation, the identities that follow from it, its own receipt and an admitted sender.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures first_command_stored_rule(stored, admitted)))]
pub fn command_is_admitted(stored: StoredCommand<'_>) -> bool {
    stored.fence != 0
        && !stored.operation.is_empty()
        && stored.names_operation
        && stored.command.0 == stored.command.1
        && is_exactly(stored.response.0, stored.response.1)
        && stored.agent.0 == stored.agent.1
        && stored.same_receipt
        && source_is_admitted(stored.source, stored.operation)
}

// Rule — A first command waits exactly while its startup is open.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures first_command_waiting_rule(status, waits)))]
pub fn command_waits(status: Option<&str>) -> bool {
    match status {
        Some(status) => status == "pending_startup",
        None => false,
    }
}

/// The hold that the row of an Agent names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredHold<'a> {
    Null,
    Key(&'a str),
    Other,
}

// Rule — The Agent names exactly the hold that its command has, and no hold when the command has none.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures first_command_hold_rule(stored, actual, same)))]
pub fn hold_is_recorded(stored: StoredHold<'_>, actual: Option<&str>) -> bool {
    match (stored, actual) {
        (StoredHold::Null, None) => true,
        (StoredHold::Key(stored), Some(actual)) => stored == actual,
        _ => false,
    }
}

/// The money that is held for a first command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FundedCommand<'a> {
    /// Each pair holds the stored value and the expected one.
    pub key: (Option<&'a str>, &'a str),
    pub owner: (Option<&'a str>, &'a str),
    pub agent: (Option<&'a str>, &'a str),
    pub policy_is_valid: bool,
    pub reserved_units: u64,
    pub used: FundUse,
}

/// What a turn has already done with a hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FundUse {
    pub settled: bool,
    pub stopped: bool,
    pub observed: u64,
    pub usage_is_final: bool,
    pub has_model_calls: bool,
    pub has_turn: bool,
    pub has_runtime: bool,
}

// Rule — A hold belongs to this command, owner and Agent under a valid policy and reserves at least one unit. While the command waits, nothing of it is used.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures first_command_funding_rule(funded, waits, valid)))]
pub fn funding_is_valid(funded: FundedCommand<'_>, waits: bool) -> bool {
    let used = funded.used;
    let untouched = !used.settled
        && !used.stopped
        && used.observed == 0
        && !used.usage_is_final
        && !used.has_model_calls
        && !used.has_turn
        && !used.has_runtime;
    is_exactly(funded.key.0, funded.key.1)
        && is_exactly(funded.owner.0, funded.owner.1)
        && is_exactly(funded.agent.0, funded.agent.1)
        && funded.policy_is_valid
        && funded.reserved_units != 0
        && (!waits || untouched)
}

/// What the row of a first command keeps about its release.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Release<'a> {
    pub names_operation: bool,
    pub fence: Option<i64>,
    pub status: Option<&'a str>,
    pub same_receipt: bool,
}

// Rule — A startup has released its command only under its own fence, for the same receipt, and when the command is queued or further.
#[cfg_attr(verus_keep_ghost, verus_spec(released => ensures first_command_release_rule(release, fence, released)))]
pub fn command_is_released(release: Release<'_>, fence: i64) -> bool {
    let left_the_startup = match release.status {
        Some(status) => {
            status == "queued"
                || status == "running"
                || status == "in_progress"
                || status == "waiting_action"
                || status == "completed"
                || status == "failed"
                || status == "cancelled"
                || status == "interrupted"
        }
        None => false,
    };
    let held = match release.fence {
        Some(stored) => stored == fence,
        None => false,
    };
    release.names_operation && held && left_the_startup && release.same_receipt
}

/// What a reservation found under the key of a first command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reserved<C> {
    /// This reservation has created the command.
    New(C),
    /// The command stood already.
    Earlier,
}

/// An earlier command has the key of a new one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EarlierCommand;

// Rule — A first message takes only the command that its own reservation has created. An earlier one is a conflict, also under the same key.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures first_command_new_rule(reserved, taken)))]
pub fn newly_reserved<C>(reserved: Reserved<C>) -> Result<C, EarlierCommand> {
    match reserved {
        Reserved::New(command) => Ok(command),
        Reserved::Earlier => Err(EarlierCommand),
    }
}

// Rule — An Agent stands without a first command only when no reuse has admitted one for it.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures first_command_absent_rule(reused, stands)))]
pub fn stands_without_command(reused: bool) -> bool {
    !reused
}

/// The evidence that a first command needs from its sender.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderEvidence {
    /// The startup, the subject and the message of the owner.
    Owner,
    /// The exact binding of the message.
    Binding,
    /// This sender never sends a first command.
    Nothing,
}

// Rule — The API speaks for the owner, and a Trigger and the onboarding through a binding. The user interface and a Channel send no first command.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures first_command_sender_rule(kind, evidence)))]
pub fn sender_evidence(kind: AgentSourceKind) -> SenderEvidence {
    match kind {
        AgentSourceKind::Api => SenderEvidence::Owner,
        AgentSourceKind::Trigger | AgentSourceKind::Onboarding => SenderEvidence::Binding,
        AgentSourceKind::UserInterface | AgentSourceKind::Channel => SenderEvidence::Nothing,
    }
}
