//! What the application lends to a startup: its readers and its writers.
//!
//! Every function runs on the store and the session of the operation that calls it.
use futures_util::future::BoxFuture;
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        agent_io::{AdmissionReceipt, CommandFailure, TriggerFirstMessageBinding},
        store::SandboxStoreError,
        Agent, AgentLogEntry, ResolvedAgentSkill, Sandbox, SandboxEvent, SandboxEventKind,
    },
    AgentId, SandboxId,
};
use mongodb::{bson::Document, ClientSession};

use super::claim::{StartupCommandWitness, StartupHierarchy};
use crate::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{log_store::AgentLogs, TransactionLogError},
    agent_log_storage::summary::LogSummary,
    guarded::GuardedWriteError,
    sandbox_storage::event_append::EventAppendError,
};

type Answer<'a, T, E> = BoxFuture<'a, Result<T, E>>;

/// The application's rule for the skills that a startup may use.
pub type CheckSkills = fn(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), String>;

/// Read the permanent Trigger binding of the first message.
pub type ReadBinding<A> =
    for<'a> fn(
        &'a A,
        &'a Agent,
        &'a mut ClientSession,
    ) -> Answer<'a, Option<TriggerFirstMessageBinding>, SandboxStoreError>;

/// Read the parents of an Agent.
pub type ReadParents<A> = for<'a> fn(
    &'a A,
    &'a Agent,
    &'a mut ClientSession,
) -> Answer<'a, Option<StartupHierarchy>, GuardedWriteError>;

/// Keep the receiver of an Agent with this member until the transaction ends.
pub type FenceReceiver<A> = for<'a> fn(
    &'a A,
    &'a AgentId,
    &'a str,
    Option<u64>,
    &'a mut ClientSession,
) -> Answer<'a, bool, GuardedWriteError>;

/// Keep the parents of an Agent unchanged until the transaction ends.
pub type PinParents<A> = for<'a> fn(
    &'a A,
    &'a StartupHierarchy,
    &'a mut ClientSession,
) -> Answer<'a, bool, GuardedWriteError>;

/// Read the durable first command that the row of an Agent names.
pub type ReadCommand<A> = for<'a> fn(
    &'a A,
    &'a Document,
    &'a Agent,
    &'a mut ClientSession,
) -> Answer<'a, StartupCommandWitness, GuardedWriteError>;

/// Fail the original first command of a startup under its fence, with its hold.
pub type FailCommand<A> = for<'a> fn(
    &'a A,
    &'a mut ClientSession,
    u64,
    &'a AdmissionReceipt,
    Option<&'a str>,
    &'a CommandFailure,
) -> Answer<'a, (), CommandApplyError>;

/// Compare the durable first command with the failure that a startup gave it.
pub type CommandFailed<A> = for<'a> fn(
    &'a A,
    &'a mut ClientSession,
    &'a Document,
    u64,
    &'a AdmissionReceipt,
    Option<&'a str>,
    &'a CommandFailure,
) -> Answer<'a, bool, CommandApplyError>;

/// Read every row of a log without segments. Damage is reported and not quarantined.
pub type ReadLog<A> =
    for<'a> fn(
        &'a A,
        &'a Agent,
        &'a mut ClientSession,
    ) -> Answer<'a, (LogSummary, Vec<AgentLogEntry>), TransactionLogError>;

/// Append one event of a Sandbox at this time, with the usage that follows from it.
pub type AppendEvent<A> = for<'a> fn(
    &'a A,
    &'a mut ClientSession,
    &'a SandboxId,
    String,
    SandboxEventKind,
) -> Answer<'a, SandboxEvent, EventAppendError>;

/// Meter a Sandbox after the write that replaced this revision.
pub type RecordSaved<A> =
    for<'a> fn(&'a A, &'a mut ClientSession, &'a Sandbox, u64) -> Answer<'a, (), EventAppendError>;

/// How the application proves that an Agent is still the claimed one.
pub struct AgentProof<A> {
    pub check_skills: CheckSkills,
    pub read_binding: ReadBinding<A>,
}

/// How the application reads the parents of an Agent and keeps them unchanged.
pub struct ParentHold<A> {
    pub read: ReadParents<A>,
    pub fence_receiver: FenceReceiver<A>,
    pub pin: PinParents<A>,
}

/// The claimed rows that a startup proves and holds before it writes.
pub struct ClaimedRows<A> {
    pub agent: AgentProof<A>,
    pub parents: ParentHold<A>,
}

/// What the application adds to the end of a starting Agent.
pub struct StartupEnd<A> {
    pub read_command: ReadCommand<A>,
    pub complete_log: ReadLog<A>,
    pub append_event: AppendEvent<A>,
    pub fail_command: FailCommand<A>,
}

/// The log that a starting Agent still writes, with the scan of a log without segments.
pub struct StartingLog<'c, A, P> {
    pub store: AgentLogs<'c, A, P>,
    pub complete: ReadLog<A>,
}
