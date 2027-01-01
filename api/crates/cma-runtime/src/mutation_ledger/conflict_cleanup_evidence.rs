//! Fenced ledger lineage capture and supersession checks for worktree-conflict
//! cleanup evidence.
use std::time::Instant;

use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{
    fence, invalid,
    ring::{self, read_outcome},
    Fenced, Ledger, MutationOutcome, MutationPermit, MutationScope,
};
use crate::failure::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConflictCleanupFenceScope {
    AgentSlot,
    Workspace,
}

/// Ledger authority snapshot captured inside the fenced publication that
/// finalized an unpublished worktree-conflict loser before binding removal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConflictCleanupFence {
    pub(crate) store_id: String,
    pub(crate) generation: u64,
    pub(crate) fence_scope: ConflictCleanupFenceScope,
    pub(crate) fenced_at: u64,
    pub(crate) originating_fence: u64,
    pub(crate) sandbox_barrier: i64,
    pub(crate) workspace_barrier: i64,
    pub(crate) admission_rank: Option<i64>,
}

/// Ledger authority snapshot recorded atomically when a later same-slot Open
/// fails before creating a successor SlotBinding or mutating slot artifacts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreBindingRefusalFence {
    pub(crate) store_id: String,
    pub(crate) generation: u64,
    pub(crate) workspace_id: String,
    pub(crate) slot_id: String,
    pub(crate) operation: String,
    pub(crate) fenced_at: u64,
    pub(crate) originating_fence: u64,
    pub(crate) sandbox_barrier: i64,
    pub(crate) workspace_barrier: i64,
    pub(crate) admission_rank: i64,
}

impl PreBindingRefusalFence {
    // formal: no decision — Borrow the complete durable fence for replay.
    pub(super) fn view(&self) -> cma_runtime::mutation_receipt::FenceView<'_> {
        cma_runtime::mutation_receipt::FenceView {
            store_id: &self.store_id,
            generation: self.generation,
            workspace_id: &self.workspace_id,
            slot_id: &self.slot_id,
            operation: &self.operation,
            fenced_at: self.fenced_at,
            originating_fence: self.originating_fence,
            sandbox_barrier: self.sandbox_barrier,
            workspace_barrier: self.workspace_barrier,
            admission_rank: self.admission_rank,
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        if uuid::Uuid::parse_str(&self.store_id).is_err()
            || self.generation == 0
            || self.workspace_id.is_empty()
            || self.workspace_id.len() > 256
            || self.workspace_id.chars().any(char::is_control)
            || self.slot_id.is_empty()
            || self.slot_id.len() > 256
            || self.slot_id.chars().any(char::is_control)
            || self.operation.len() != 64
            || !self
                .operation
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || self.originating_fence == 0
            || self.fenced_at < self.originating_fence
            || self.sandbox_barrier < 0
            || self.workspace_barrier < 0
            || self.admission_rank <= 0
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(super) struct LoserReceipt {
    pub(super) action: String,
    pub(super) origin: Vec<u8>,
    pub(super) sandbox_barrier: i64,
    pub(super) workspace_barrier: i64,
    pub(super) admission_rank: i64,
    pub(super) state: i64,
}

pub(super) fn read_store_id(db: &Connection) -> Result<String> {
    let bytes: Vec<u8> = db
        .query_row("SELECT store_id FROM metadata WHERE singleton=1", [], |r| {
            r.get(0)
        })
        .map_err(|_| invalid())?;
    uuid::Uuid::from_slice(&bytes)
        .map(|id| id.to_string())
        .map_err(|_| invalid())
}

pub(super) fn read_loser_receipt(
    db: &Connection,
    child_scope: &str,
    operation: &str,
) -> Result<Option<LoserReceipt>> {
    db.query_row(
        "SELECT action, origin, sandbox_barrier, workspace_barrier, admission_rank, state
         FROM mutation_receipts
         WHERE scope = ? AND operation = ?",
        params![child_scope, operation],
        |row| {
            Ok(LoserReceipt {
                action: row.get(0)?,
                origin: row.get(1)?,
                sandbox_barrier: row.get(2)?,
                workspace_barrier: row.get(3)?,
                admission_rank: row.get(4)?,
                state: row.get(5)?,
            })
        },
    )
    .optional()
    .map_err(|_| invalid())
}

pub(super) fn verify_purge_receipt(operation: &str, slot: &str, outcome: &[u8]) -> Result<()> {
    let MutationOutcome::Completed { receipt } =
        serde_json::from_slice(outcome).map_err(|_| invalid())?
    else {
        return Err(invalid());
    };
    let receipt: PurgeAgentSlotReceipt = serde_json::from_value(receipt).map_err(|_| invalid())?;
    if receipt.rt_op_id != operation || receipt.slot.as_str() != slot {
        return Err(invalid());
    }
    Ok(())
}

impl Ledger {
    /// Capture exact fenced ledger lineage for a conflicting slot binding and
    /// run synchronous cleanup finalization inside the permit transaction.
    pub(crate) async fn publish_conflict_cleanup<T: Send + 'static>(
        &self,
        permit: &MutationPermit,
        workspace_id: String,
        slot: String,
        operation: String,
        publish: impl FnOnce(ConflictCleanupFence) -> Result<T> + Send + 'static,
    ) -> Fenced<T> {
        let generation = self.config.generation;
        self.with_mutation(permit, move |db, permit| {
            if read_outcome(db, permit)?.0 != 1 {
                return Err(invalid());
            }
            let store_id = read_store_id(db)?;
            let (fence_scope, sandbox_barrier, workspace_barrier) = match permit.scope() {
                MutationScope::AgentSlot {
                    workspace,
                    slot: permit_slot,
                } if workspace == &workspace_id && permit_slot == &slot => {
                    let parents = permit.scope().parent_barriers(db)?;
                    (ConflictCleanupFenceScope::AgentSlot, parents[0], parents[1])
                }
                MutationScope::Workspace { workspace } if workspace == &workspace_id => {
                    let sandbox_barrier = permit.workspace_removal_barrier(&workspace_id)?;
                    let workspace_scope = permit.scope().key()?;
                    let (parent_barrier, blocked): (i64, i64) = db
                        .query_row(
                            "SELECT barrier, blocked FROM mutation_scopes WHERE scope = ?",
                            [&workspace_scope],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .map_err(|_| invalid())?;
                    if blocked != 1 || parent_barrier <= 0 {
                        return Err(invalid());
                    }
                    (
                        ConflictCleanupFenceScope::Workspace,
                        sandbox_barrier,
                        parent_barrier - 1,
                    )
                }
                _ => return Err(invalid()),
            };
            let child_scope = MutationScope::AgentSlot {
                workspace: workspace_id,
                slot,
            }
            .key()?;
            let (originating_fence, admission_rank) =
                match read_loser_receipt(db, &child_scope, &operation)? {
                    Some(receipt) => {
                        if receipt.action != "open_agent_complete"
                            || !matches!(receipt.state, 1 | 3)
                            || receipt.sandbox_barrier != sandbox_barrier
                            || receipt.workspace_barrier != workspace_barrier
                        {
                            return Err(invalid());
                        }
                        (
                            fence::decode(&receipt.origin)?,
                            Some(receipt.admission_rank),
                        )
                    }
                    None => (permit.originating_fence(), None),
                };
            publish(ConflictCleanupFence {
                store_id,
                generation,
                fence_scope,
                fenced_at: permit.accepted_fence(),
                originating_fence,
                sandbox_barrier,
                workspace_barrier,
                admission_rank,
            })
        })
        .await
    }

    /// Settle an admitted `open_agent_complete` as a fenced pre-binding
    /// no-change refusal inside the permit transaction after verifying no
    /// successor binding or home was created for the slot.
    pub(crate) async fn finish_pre_binding_refusal(
        &self,
        permit: &MutationPermit,
        expected_operation: String,
        code: String,
        detail: String,
        verify_unchanged: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Fenced<()> {
        let generation = self.config.generation;
        let start = Instant::now();
        match self
            .with_mutation(permit, move |db, permit| {
                let MutationScope::AgentSlot { workspace, slot } = permit.scope() else {
                    return Err(invalid());
                };
                if permit.mutation.action != "open_agent_complete"
                    || permit.mutation.rt_op_id != expected_operation
                {
                    return Err(invalid());
                }
                let store_id = read_store_id(db)?;
                let [sandbox_barrier, workspace_barrier] = permit.scope().parent_barriers(db)?;
                let provenance = PreBindingRefusalFence {
                    store_id,
                    generation,
                    workspace_id: workspace.clone(),
                    slot_id: slot.clone(),
                    operation: expected_operation,
                    fenced_at: permit.accepted_fence(),
                    originating_fence: permit.originating_fence(),
                    sandbox_barrier,
                    workspace_barrier,
                    admission_rank: permit.admission_rank,
                };
                let outcome = MutationOutcome::PreBindingRefused {
                    code,
                    detail,
                    provenance: Box::new(provenance),
                };
                let bytes = outcome.encode()?;
                let (state, prior) = read_outcome(db, permit)?;
                if state != 1 {
                    return if prior.as_ref().is_some_and(|p| p.matches_finish(&outcome)) {
                        Ok((false, None, 0))
                    } else {
                        Err(invalid())
                    };
                }
                verify_unchanged()?;
                ring::finish(db, permit, outcome, bytes)
            })
            .await?
        {
            Ok((new, rank, evicted)) => {
                permit.observe("finish", new, rank, evicted, start);
                Ok(Ok(()))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    /// Read durable store and barrier lineage during startup recovery of an
    /// already-committed conflicting worktree cleanup.
    pub(crate) async fn read_conflict_cleanup_fence(
        &self,
        workspace_id: String,
        slot: String,
        operation: String,
    ) -> Result<ConflictCleanupFence> {
        self.verify()?;
        let generation = self.config.generation;
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| invalid())?;
                let store_id = read_store_id(&tx)?;
                let child_scope = MutationScope::AgentSlot {
                    workspace: workspace_id.clone(),
                    slot,
                }
                .key()?;
                let child_fence: Option<Vec<u8>> = tx
                    .query_row(
                        "SELECT current_fence FROM mutation_scopes WHERE scope = ?",
                        [&child_scope],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|_| invalid())?;
                let child_fence = child_fence
                    .as_deref()
                    .map(fence::decode)
                    .transpose()?
                    .unwrap_or(0);
                let result = match read_loser_receipt(&tx, &child_scope, &operation)? {
                    Some(receipt) => {
                        if receipt.action != "open_agent_complete"
                            || !matches!(receipt.state, 1 | 3)
                        {
                            return Err(invalid());
                        }
                        let originating_fence = fence::decode(&receipt.origin)?;
                        ConflictCleanupFence {
                            store_id,
                            generation,
                            fence_scope: ConflictCleanupFenceScope::AgentSlot,
                            fenced_at: child_fence.max(originating_fence),
                            originating_fence,
                            sandbox_barrier: receipt.sandbox_barrier,
                            workspace_barrier: receipt.workspace_barrier,
                            admission_rank: Some(receipt.admission_rank),
                        }
                    }
                    None => {
                        let sandbox_scope = MutationScope::Sandbox.key()?;
                        let sandbox_barrier: i64 = tx
                            .query_row(
                                "SELECT barrier FROM mutation_scopes WHERE scope = ?",
                                [&sandbox_scope],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(|_| invalid())?
                            .unwrap_or(0);
                        let workspace_scope = MutationScope::Workspace {
                            workspace: workspace_id,
                        }
                        .key()?;
                        let workspace_state: Option<(i64, i64)> = tx
                            .query_row(
                                "SELECT barrier, blocked FROM mutation_scopes WHERE scope = ?",
                                [&workspace_scope],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )
                            .optional()
                            .map_err(|_| invalid())?;
                        let workspace_barrier = match workspace_state {
                            Some((barrier, 1)) if barrier > 0 => barrier - 1,
                            Some((barrier, _)) => barrier,
                            None => 0,
                        };
                        ConflictCleanupFence {
                            store_id,
                            generation,
                            fence_scope: ConflictCleanupFenceScope::AgentSlot,
                            fenced_at: child_fence,
                            originating_fence: 0,
                            sandbox_barrier,
                            workspace_barrier,
                            admission_rank: None,
                        }
                    }
                };
                tx.commit().map_err(|_| invalid())?;
                Ok(result)
            })
            .await
    }

    /// Return whether a conflict-cleanup evidence entry's Workspace incarnation
    /// has already been superseded by a settled removal or newer barrier.
    pub(crate) async fn conflict_cleanup_evidence_superseded(
        &self,
        workspace_id: String,
        evidence: ConflictCleanupFence,
    ) -> Result<bool> {
        self.verify()?;
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| invalid())?;
                if evidence.store_id != read_store_id(&tx)? {
                    tx.commit().map_err(|_| invalid())?;
                    return Ok(false);
                }
                let sandbox_scope = MutationScope::Sandbox.key()?;
                let sandbox_barrier: i64 = tx
                    .query_row(
                        "SELECT barrier FROM mutation_scopes WHERE scope = ?",
                        [&sandbox_scope],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|_| invalid())?
                    .unwrap_or(0);
                if evidence.sandbox_barrier < sandbox_barrier {
                    tx.commit().map_err(|_| invalid())?;
                    return Ok(true);
                }
                let workspace_scope = MutationScope::Workspace {
                    workspace: workspace_id,
                }
                .key()?;
                let state: Option<(i64, i64)> = tx
                    .query_row(
                        "SELECT barrier, blocked FROM mutation_scopes WHERE scope = ?",
                        [&workspace_scope],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .map_err(|_| invalid())?;
                let superseded = match state {
                    Some((barrier, blocked)) if barrier > evidence.workspace_barrier => {
                        if blocked == 0 || barrier > evidence.workspace_barrier + 1 {
                            true
                        } else {
                            let pending_removal: bool = tx
                                .query_row(
                                    "SELECT EXISTS(
                                         SELECT 1 FROM mutation_receipts
                                         WHERE scope = ? AND action = 'remove_workspace'
                                           AND state IN (0, 1)
                                     )",
                                    [&workspace_scope],
                                    |row| row.get(0),
                                )
                                .map_err(|_| invalid())?;
                            !pending_removal
                        }
                    }
                    _ => false,
                };
                tx.commit().map_err(|_| invalid())?;
                Ok(superseded)
            })
            .await
    }
}
