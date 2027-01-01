//! Close what the inventory captured, then choose how the parent takes its seal.

use layer2_core::sandbox::SandboxEventKind;
use layer2_core::{AgentId, WorkspaceId};
use mongodb::ClientSession;

use super::rules::{seal_path, seal_status_change, sealed_events, SealPath, SealedEvents};
use super::write::{SealEvidence, SealWrites};
use super::{RetirementEnd, RetirementFinishCalls, SealedRetirement};
use crate::operation_claims::folded_retirement::FoldedClaim;
use crate::sandbox_transactions::retirement_writes::RetirementWriteBatch;
use crate::sandbox_transactions::{corrupt, ApplyError};
use crate::CoreStore;

/// One event for each closed child, and one for the change of status.
// formal: core — Name each closed child and the change of status, and refuse a count that does not fit. | Layer 2 SandboxEventKind | sandbox_transactions::retirement_finish::rules::sealed_events orders the events. | sandbox_transactions::retirement_finish::rules::sealed_events
fn seal_event_kinds(
    agents: Vec<AgentId>,
    workspaces: Vec<WorkspaceId>,
    change: Option<SandboxEventKind>,
) -> Result<SealedEvents<SandboxEventKind>, ApplyError> {
    let agents = agents.into_iter();
    let agents = agents.map(|agent_id| SandboxEventKind::AgentDeleted { agent_id });
    let workspaces = workspaces.into_iter();
    let workspaces =
        workspaces.map(|workspace_id| SandboxEventKind::WorkspaceRemoved { workspace_id });
    sealed_events(agents.collect(), workspaces.collect(), change)
        .ok_or_else(|| corrupt("retirement event count overflow"))
}

impl CoreStore {
    /// Seal a retirement in the caller's transaction, after its inventory.
    /// The Agents close before the debts, and the debts before the parent takes its seal.
    // formal: blocked — Run the steps of the other owners in their order, then seal the parent on the proved path. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_finish::rules::seal_path, sandbox_transactions::retirement_finish::rules::seal_status_change and sandbox_transactions::retirement_finish::rules::sealed_events. | retirement_finish::a_waiting_parent_is_sealed_in_one_batch
    pub async fn finish_retirement_seal<S, I, A, B, U>(
        &self,
        store: &S,
        session: &mut ClientSession,
        end: RetirementEnd<I>,
        claim: Option<&FoldedClaim<'_>>,
        calls: &RetirementFinishCalls<S, I, A, B, U>,
    ) -> Result<SealedRetirement, ApplyError> {
        let RetirementEnd {
            deferred_parent,
            previous_status,
            receipt,
            now,
            preceding_pause,
            preceding_replacement,
            closed_agents: mut agents,
            removed_workspaces,
            workspace_writes,
            usage,
            mut inventory,
        } = end;
        let mut agent_writes = RetirementWriteBatch::default();
        let (closed, settlement) =
            (calls.close_agents)(store, session, &mut inventory, &mut agent_writes).await?;
        agents.extend(closed);

        let mut debt_writes = RetirementWriteBatch::default();
        let debts = (calls.seal_debts)(store, session, inventory, &mut debt_writes).await?;
        let seal = SealEvidence::new(&receipt, preceding_pause, preceding_replacement, debts)?;
        let change = seal_status_change(previous_status);
        let change = change.map(|(from, to)| SandboxEventKind::StatusChanged { from, to });
        let events = seal_event_kinds(agents, removed_workspaces, change)?;
        let writes = SealWrites {
            receipt,
            now,
            seal,
            event_count: i64::try_from(events.kinds.len()).map_err(corrupt)?,
            events,
            children: [agent_writes, workspace_writes, debt_writes],
            settlement,
            usage,
            claim,
        };
        match seal_path(deferred_parent) {
            SealPath::WithParent(parent) => {
                self.seal_with_parent(store, session, parent, writes, calls)
                    .await
            }
            SealPath::AfterChildren => {
                self.seal_after_children(store, session, writes, calls)
                    .await
            }
        }
    }
}
