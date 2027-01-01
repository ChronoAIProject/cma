//! Decide what may end a send whose delivery is still open.
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_send_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentOperationDelivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

/// What the control plane itself knows about one message send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendState {
    /// The send was admitted, and no result was recorded.
    Fenced,
    /// The writer ended without knowing whether the input arrived.
    Unclear,
    /// The write or the execution was confirmed.
    Received,
    /// The send already has its final result.
    Closed,
}

/// What the original runtime proved about the same send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeProof {
    /// No proof, which includes silence, a refusal to answer and another send.
    Missing,
    /// The input was never admitted and will be refused from now on.
    NeverReceived,
    /// The input was admitted and its turn has stopped.
    Stopped,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendEnd {
    Open,
    NotReceived,
    Stopped,
}

impl AgentOperationDelivery {
    // Rule — Only a fenced delivery is still fenced, only one that needs recovery is unclear, and only a confirmed write or an observed execution counts as received. The two failed deliveries are closed.
    #[cfg_attr(verus_keep_ghost, verus_spec(state => ensures delivery_state_rule(self, state)))]
    pub fn send_state(self) -> SendState {
        match self {
            Self::DispatchFenced => SendState::Fenced,
            Self::RecoveryRequired => SendState::Unclear,
            Self::WriteConfirmed | Self::ExecutionObserved => SendState::Received,
            Self::PreWriteFailed | Self::RuntimeLost => SendState::Closed,
        }
    }
}

/// The send as its command recorded it. `observed` is the later delivery that
/// the command copied from the operation, if it copied one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandSend {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    pub dispatched: AgentOperationDelivery,
    pub observed: Option<AgentOperationDelivery>,
}

/// The Agent's current operation, which may belong to other work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationSend<'a> {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    /// The wire tag of the operation's kind.
    pub kind: &'a str,
    pub delivery: AgentOperationDelivery,
}

/// How a runtime's seal relates to the send that is being settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SealCheck {
    /// The seal proves for this exact send that it was never admitted.
    pub unwritten: bool,
    /// The seal proves for this exact send that its turn stopped.
    pub stopped: bool,
    /// The settlement also ends an owner's written Stop.
    pub interrupted: bool,
    /// The turn has output that is not committed yet.
    pub partial: bool,
}

// Rule — A send without a confirmed write waits for the runtime's own proof. One with a confirmed write never does.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures awaits_proof_rule(state, waits)))]
pub fn awaits_proof(state: SendState) -> bool {
    matches!(state, SendState::Fenced | SendState::Unclear)
}

// Rule — A send ends as not received only on the runtime's proof that it never admitted the input, and only while no write was confirmed. A missing proof leaves it open, whatever its state.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures send_end_rule(state, proof, end)))]
pub fn send_end(state: SendState, proof: RuntimeProof) -> SendEnd {
    match proof {
        RuntimeProof::Missing => SendEnd::Open,
        RuntimeProof::NeverReceived => {
            if awaits_proof(state) {
                SendEnd::NotReceived
            } else {
                SendEnd::Open
            }
        }
        RuntimeProof::Stopped => {
            if matches!(state, SendState::Closed) {
                SendEnd::Open
            } else {
                SendEnd::Stopped
            }
        }
    }
}

// Rule — Both records together give the state of one send. Only a message operation of the same sequence is that send. The command may lag behind the operation of the same sequence, and never runs ahead of it. A confirmed write in either record counts. Records that do not fit together leave nothing to settle.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures joined_state_rule(command, operation, state)))]
pub fn joined_state(command: CommandSend, operation: Option<OperationSend<'_>>) -> SendState {
    let recorded = match command.observed {
        Some(observed) => observed.send_state(),
        None => command.dispatched.send_state(),
    };
    let current = match operation {
        Some(operation)
            if operation.kind == "send_message" && operation.sequence == command.sequence =>
        {
            operation.delivery.send_state()
        }
        _ => SendState::Closed,
    };
    match (recorded, current) {
        (SendState::Received, _) => SendState::Received,
        (SendState::Fenced | SendState::Unclear, SendState::Received) => SendState::Received,
        (SendState::Fenced, SendState::Fenced) => SendState::Fenced,
        (SendState::Fenced | SendState::Unclear, SendState::Unclear) => SendState::Unclear,
        _ => SendState::Closed,
    }
}

// Rule — The runtime may be asked whether it ever admitted the input only for a send that both records leave without a confirmed write, on the same turn and the same runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures asks_runtime_rule(command, operation, asks)))]
pub fn asks_runtime(command: CommandSend, operation: Option<OperationSend<'_>>) -> bool {
    let same_runtime = match operation {
        Some(operation) => {
            operation.turn == command.turn && operation.generation == command.generation
        }
        None => false,
    };
    same_runtime
        && matches!(command.dispatched, AgentOperationDelivery::DispatchFenced)
        && awaits_proof(joined_state(command, operation))
}

// Rule — A live claim holds the question back, because its writer may still be sending. It no longer does once both records of this send say that the writer ended without a result. A claim ends at its own time. Everything else is decided as before.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures asks_now_rule(command, operation, claimed_until, now, asks)))]
pub fn asks_now(
    command: CommandSend,
    operation: Option<OperationSend<'_>>,
    claimed_until: Option<u64>,
    now: u64,
) -> bool {
    let claim_ended = match claimed_until {
        Some(until) => now >= until,
        None => true,
    };
    let writer_ended = matches!(
        command.observed,
        Some(AgentOperationDelivery::RecoveryRequired)
    ) && matches!(joined_state(command, operation), SendState::Unclear);
    asks_runtime(command, operation) && (claim_ended || writer_ended)
}

// Rule — A seal ends the send as not received only if it proves this for a send that may be asked about, with no written Stop and no uncommitted output. Otherwise a stop proved for this send ends it as stopped, unless it is closed. Every other seal leaves it open.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures settled_end_rule(command, operation, seal, end)))]
pub fn settled_end(
    command: CommandSend,
    operation: Option<OperationSend<'_>>,
    seal: SealCheck,
) -> SendEnd {
    let proof =
        if seal.unwritten && !seal.interrupted && !seal.partial && asks_runtime(command, operation)
        {
            RuntimeProof::NeverReceived
        } else if seal.stopped {
            RuntimeProof::Stopped
        } else {
            RuntimeProof::Missing
        };
    send_end(joined_state(command, operation), proof)
}

/// What a check of one open turn may do at the original runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnCheck {
    /// Read the durable records only.
    Observe,
    /// Ask whether the input was ever admitted. This stops nothing.
    Ask,
    /// Ask as well, and stop the turn if it has made no progress.
    Stop,
}

// Rule — A check may stop a turn only for an owner's Stop or with automatic stops switched on. A send without a confirmed write may always be asked about, because the question stops nothing. Without a runtime to ask, only the records are read.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures turn_check_rule(runtime, automatic_stops, requested_stop, state, check)))]
pub fn turn_check(
    runtime: bool,
    automatic_stops: bool,
    requested_stop: bool,
    state: SendState,
) -> TurnCheck {
    if !runtime {
        TurnCheck::Observe
    } else if automatic_stops || requested_stop {
        TurnCheck::Stop
    } else if awaits_proof(state) {
        TurnCheck::Ask
    } else {
        TurnCheck::Observe
    }
}

/// What a seal must show besides the end of its send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SealedOutputCheck {
    /// The seal names the output that is already committed.
    pub agrees: bool,
    /// The turn has output that is not committed yet.
    pub partial: bool,
    /// The seal covers the output up to a position.
    pub through: bool,
    /// The time of the settlement can be read.
    pub dated: bool,
}

// Rule — A seal settles a turn only if it ends the send and agrees with the committed output. Output that is not committed yet must be covered by the seal, and the settlement needs a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures seal_settles_rule(end, output, settles)))]
pub fn seal_settles(end: SendEnd, output: SealedOutputCheck) -> bool {
    !matches!(end, SendEnd::Open)
        && output.agrees
        && (!output.partial || output.through)
        && output.dated
}

// Rule — Only a stopped turn keeps the evidence of its prompt, and only while the operation of the same sequence has no confirmed write. A refused send never ran, and a later control is another input.
#[cfg_attr(verus_keep_ghost, verus_spec(keeps => ensures keeps_prompt_rule(end, command, operation, keeps)))]
pub fn keeps_prompt(
    end: SendEnd,
    command: CommandSend,
    operation: Option<OperationSend<'_>>,
) -> bool {
    let same_open_send = match operation {
        Some(operation) => {
            operation.sequence == command.sequence && awaits_proof(operation.delivery.send_state())
        }
        None => false,
    };
    matches!(end, SendEnd::Stopped) && same_open_send
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentOperationDelivery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentOperationDelivery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
