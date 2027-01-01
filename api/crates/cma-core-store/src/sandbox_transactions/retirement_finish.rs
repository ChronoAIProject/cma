//! The writes that seal a retirement after its inventory.

pub use cma_sandbox_domain::outbox_debt::{
    DebtRef, ExpectedDebtGroup, ExpectedDebtGroups, RetirementNoEffectProof,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::{Sandbox, SandboxEvent};
use layer2_core::{AgentId, SubjectId, WorkspaceId};
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::retirement_seal::{RetirementOutcome, RetirementReceipt};
use super::retirement_writes::RetirementWriteBatch;
use super::ApplyError;

mod plan;
pub mod rules;
mod write;
pub(super) use write::owner_lock;
#[doc(hidden)]
pub use write::parent_filter;

/// The parent write that waits for the seal, so that both become one update.
pub struct DeferredParentWrite {
    pub owner: SubjectId,
    pub previous_status: SandboxStatus,
    pub admission_guard: Document,
    pub current_fence: Option<u64>,
    pub previous_seq: i64,
    pub set_fields: Document,
    pub unset_fields: Document,
    pub retiring_sandbox: Sandbox,
}

/// What the retirement captured and closed before its seal.
/// `I` is the inventory of the application with the rows that it read ahead.
pub struct RetirementEnd<I> {
    pub deferred_parent: Option<DeferredParentWrite>,
    pub previous_status: SandboxStatus,
    pub receipt: RetirementReceipt,
    pub now: String,
    /// The pause and the replacement that this retirement ended.
    pub preceding_pause: Option<Result<Document, ApplyError>>,
    pub preceding_replacement: Option<Result<Document, ApplyError>>,
    /// The Agents that this transaction has closed already.
    pub closed_agents: Vec<AgentId>,
    pub removed_workspaces: Vec<WorkspaceId>,
    pub workspace_writes: RetirementWriteBatch,
    /// The usage row, when it was read ahead.
    pub usage: Option<Option<Document>>,
    pub inventory: I,
}

/// The debts that the seal expects, and the proofs of the groups that owe nothing.
pub struct SealedDebts {
    pub expected: ExpectedDebtGroups,
    pub no_effect: Vec<RetirementNoEffectProof>,
}

/// The sealed retirement. `claim_outcome` is the stored answer of its operation claim.
pub struct SealedRetirement {
    pub outcome: RetirementOutcome,
    pub sandbox: Sandbox,
    pub claim_outcome: Option<Vec<u8>>,
}

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// The steps that the owners of the Agents, the debts, the budgets and the usage keep.
/// `A` is the open settlement of the closed Agents, `B` its planned budgets and `U` the new usage.
pub struct RetirementFinishCalls<S, I, A, B, U> {
    /// Queue the end of the captured Agents and name them.
    pub close_agents: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a mut I,
        &'a mut RetirementWriteBatch,
    ) -> Step<'a, (Vec<AgentId>, A)>,
    /// Queue or write the debts of the inventory and return the checked groups.
    pub seal_debts: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        I,
        &'a mut RetirementWriteBatch,
    ) -> Step<'a, SealedDebts>,
    /// Read the unfinished commands of the closed Agents and queue their end.
    pub queue_settlement: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a mut A,
        &'a str,
        &'a mut RetirementWriteBatch,
    ) -> Step<'a, B>,
    /// Finish the budgets of the commands that the batch has ended.
    pub finish_settlement:
        for<'a> fn(&'a S, &'a mut ClientSession, &'a A, &'a str, B) -> Step<'a, ()>,
    pub usage: UsageCalls<S, U>,
}

/// The steps of the usage owner.
pub struct UsageCalls<S, U> {
    /// Queue the usage of these events for a Sandbox row that is not written yet.
    pub queue: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        (&'a Sandbox, &'a [SandboxEvent]),
        Option<Option<Document>>,
        &'a mut RetirementWriteBatch,
    ) -> Step<'a, Option<U>>,
    /// Export the usage that the batch has written.
    pub export: for<'a> fn(&'a S, &'a mut ClientSession, &'a Sandbox, U) -> Step<'a, ()>,
    /// Write the usage of these events for the stored Sandbox row and return its Sandbox.
    pub append: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        (&'a Document, &'a [SandboxEvent]),
        Option<Option<Document>>,
    ) -> Step<'a, Sandbox>,
}
