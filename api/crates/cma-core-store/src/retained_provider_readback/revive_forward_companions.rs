//! Decisions for the companions of an Active Revive publication.

use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_forward_companions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardReviveCommand<'a, Code, Error> {
    Runnable,
    Failed { code: Code, at: &'a str },
    Refused(Error),
}

// Rule — Only a Ready or Failed Agent settles its wake command after Active publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures forward_revive_command_result(status, at, unavailable, conflict, result)
))]
pub fn forward_revive_command<'a, Code, Error>(
    status: AgentStatus,
    at: &'a str,
    unavailable: Code,
    conflict: Error,
) -> ForwardReviveCommand<'a, Code, Error> {
    match status {
        AgentStatus::Ready => ForwardReviveCommand::Runnable,
        AgentStatus::Failed => ForwardReviveCommand::Failed { code: unavailable, at },
        _ => ForwardReviveCommand::Refused(conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardReviveAgentWriter {
    Segmented,
    Legacy,
}

// Rule — Check the actual attachment before decoding the Agent row and choosing its writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forward_revive_agent_format_one_answer(status, attachment_present, read_format),
    ensures forward_revive_agent_writer_result(status, attachment_present, read_format, conflict, result),
))]
pub fn forward_revive_agent_writer<Format, Error, Read>(
    status: AgentStatus,
    attachment_present: bool,
    read_format: Read,
    conflict: Error,
) -> Result<ForwardReviveAgentWriter, Error>
where
    Read: FnOnce() -> Result<Option<Format>, Error>,
{
    if matches!(status, AgentStatus::Ready) != attachment_present {
        return Err(conflict);
    }
    Ok(match read_format()? {
        Some(_) => ForwardReviveAgentWriter::Segmented,
        None => ForwardReviveAgentWriter::Legacy,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardReviveOwnerClosure<Slots, Predecessor, Proof> {
    Return(Confirmed<()>),
    WithClosure {
        slots: Slots,
        predecessor: Predecessor,
        pause_proof: Proof,
    },
    WithoutClosure,
}

// Rule — Only an applied Active write can carry a complete owner Stop closure.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures forward_revive_owner_closure_result(published, slots, predecessor, pause_proof, result)
))]
pub fn forward_revive_owner_closure<Slots, Predecessor, Proof>(
    published: Confirmed<()>,
    slots: Option<Slots>,
    predecessor: Option<Predecessor>,
    pause_proof: Option<Proof>,
) -> ForwardReviveOwnerClosure<Slots, Predecessor, Proof> {
    if !matches!(published, Confirmed::Applied(())) {
        return ForwardReviveOwnerClosure::Return(published);
    }
    match (slots, predecessor, pause_proof) {
        (Some(slots), Some(predecessor), Some(pause_proof)) => {
            ForwardReviveOwnerClosure::WithClosure { slots, predecessor, pause_proof }
        }
        _ => ForwardReviveOwnerClosure::WithoutClosure,
    }
}

/// The work after the segmented rows have been staged in the same transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardReviveCompanion<Credential, Legacy, Tombstones, Event> {
    VerifyCredential(Credential),
    PublishLegacy(Vec<Legacy>),
    ClearTombstones(Tombstones),
    SettleCommands,
    RecordUsage,
    AppendEvents(Vec<Event>),
}

// Rule — Verify any retained credential before legacy Agent writes, then clear the exact tombstones, settle commands, record usage and append the original events in order.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures forward_revive_post_write_result(credential, legacy, tombstones, events, plan@)
))]
pub fn forward_revive_post_write<C, L, T, E>(
    credential: Option<C>,
    legacy: Vec<L>,
    tombstones: T,
    events: Vec<E>,
) -> Vec<ForwardReviveCompanion<C, L, T, E>> {
    use ForwardReviveCompanion::*;

    let mut plan = Vec::new();
    if let Some(credential) = credential {
        plan.push(VerifyCredential(credential));
    }
    plan.push(PublishLegacy(legacy));
    plan.push(ClearTombstones(tombstones));
    plan.push(SettleCommands);
    plan.push(RecordUsage);
    plan.push(AppendEvents(events));
    plan
}

/// The lifecycle fence observed only after the current phase row is missing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForwardReviveFence {
    Current,
    Stale,
    Superseded,
}

/// A forward terminal observation, taken in the current transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForwardReviveRead<T> {
    Phase(Option<T>),
    MissFence(ForwardReviveFence),
    Replay(bool),
}

/// The next effect or exact terminal result of a forward read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardReviveReadNext<T> {
    Current(T),
    CheckFence,
    ReadReplay,
    Return(Confirmed<()>),
}

// Rule — A live current row proceeds directly. A miss checks the fence before replay, and replay accepts only the exact qualified receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures forward_revive_read_result(observation, next)))]
pub fn forward_revive_read<T>(observation: ForwardReviveRead<T>) -> ForwardReviveReadNext<T> {
    use ForwardReviveRead as Seen;
    use ForwardReviveReadNext as Next;
    match observation {
        Seen::Phase(Some(row)) => Next::Current(row),
        Seen::Phase(None) => Next::CheckFence,
        Seen::MissFence(ForwardReviveFence::Current) => Next::ReadReplay,
        Seen::MissFence(ForwardReviveFence::Stale) => Next::Return(Confirmed::StaleFence),
        Seen::MissFence(ForwardReviveFence::Superseded) => Next::Return(Confirmed::Superseded),
        Seen::Replay(true) => Next::Return(Confirmed::Replayed(())),
        Seen::Replay(false) => Next::Return(Confirmed::Superseded),
    }
}
