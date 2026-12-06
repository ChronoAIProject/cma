//! Fenced ledger absence checks for worktree-conflict cleanup evidence during
//! scoped Workspace removal and PurgeAgentSlot replay.
use rusqlite::{params, OptionalExtension};

use super::conflict_cleanup_evidence::{
    read_store_id, verify_purge_receipt, ConflictCleanupFence, ConflictCleanupFenceScope,
};
use super::{fence, invalid, ring::read_outcome, Fenced, Ledger, MutationPermit, MutationScope};

struct ConflictAbsentRow {
    origin: Vec<u8>,
    sandbox_barrier: i64,
    workspace_barrier: i64,
    loser_rank: i64,
    child_fence: Vec<u8>,
    child_admissions: i64,
    parent_barrier: i64,
}

impl Ledger {
    /// Corroborate slot absence during Workspace removal using durable, fenced
    /// worktree-conflict cleanup evidence when no completed Purge receipt
    /// settles the child scope alone.
    pub(crate) async fn workspace_slot_conflict_absent(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
        slot: &str,
        operation: &str,
        evidence: ConflictCleanupFence,
    ) -> Fenced<bool> {
        let workspace_id = workspace_id.to_owned();
        let slot = slot.to_owned();
        let operation = operation.to_owned();
        let current_generation = self.config.generation;
        self.with_mutation(permit, move |db, permit| {
            let sandbox_barrier = permit.workspace_removal_barrier(&workspace_id)?;
            if read_outcome(db, permit)?.0 != 1 {
                return Err(invalid());
            }
            if evidence.store_id != read_store_id(db)?
                || evidence.generation == 0
                || evidence.generation > current_generation
                || evidence.fenced_at == 0
                || evidence.originating_fence == 0
            {
                return Ok(false);
            }
            let Some(expected_rank) = evidence.admission_rank else {
                return Ok(false);
            };
            let workspace_scope = permit.scope().key()?;
            let child_scope = MutationScope::AgentSlot {
                workspace: workspace_id,
                slot: slot.clone(),
            }
            .key()?;
            let row = db
                .query_row(
                    "SELECT r.origin, r.sandbox_barrier, r.workspace_barrier, r.admission_rank,
                            child.current_fence, child.admissions, parent.barrier
                     FROM mutation_receipts AS r
                     JOIN mutation_scopes AS child ON child.scope = r.scope
                     JOIN mutation_scopes AS parent ON parent.scope = ?
                     WHERE r.scope = ? AND r.operation = ?
                       AND r.action = 'open_agent_complete'
                       AND r.state IN (1, 3)
                       AND NOT EXISTS (
                           SELECT 1 FROM mutation_receipts AS pending
                           WHERE pending.scope = r.scope
                             AND pending.state IN (1, 4)
                             AND NOT (pending.operation = r.operation AND pending.state = 1)
                       )
                       AND parent.blocked = 1
                       AND r.workspace_barrier = parent.barrier - 1
                       AND r.sandbox_barrier = ?",
                    params![workspace_scope, child_scope, operation, sandbox_barrier],
                    |row| {
                        Ok(ConflictAbsentRow {
                            origin: row.get(0)?,
                            sandbox_barrier: row.get(1)?,
                            workspace_barrier: row.get(2)?,
                            loser_rank: row.get(3)?,
                            child_fence: row.get(4)?,
                            child_admissions: row.get(5)?,
                            parent_barrier: row.get(6)?,
                        })
                    },
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some(row) = row else {
                return Ok(false);
            };
            let r_origin = fence::decode(&row.origin)?;
            let child_fence = fence::decode(&row.child_fence)?;
            let fence_valid = match evidence.fence_scope {
                ConflictCleanupFenceScope::AgentSlot => {
                    evidence.fenced_at >= r_origin && evidence.fenced_at <= child_fence
                }
                ConflictCleanupFenceScope::Workspace => {
                    evidence.fenced_at <= permit.accepted_fence()
                }
            };
            if !fence_valid
                || evidence.originating_fence != r_origin
                || evidence.sandbox_barrier != row.sandbox_barrier
                || evidence.workspace_barrier != row.workspace_barrier
                || expected_rank != row.loser_rank
            {
                return Ok(false);
            }
            if row.loser_rank == row.child_admissions {
                return Ok(true);
            }
            // If operations followed the conflict loser, only completed
            // PurgeAgentSlot receipts under the same Workspace barrier qualify.
            let closing_barrier = row.parent_barrier - 1;
            let non_purge_after: bool = db
                .query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM mutation_receipts AS later
                         WHERE later.scope = ? AND later.admission_rank > ?
                           AND NOT (
                               later.action = 'purge_agent_slot'
                               AND later.state = 2
                               AND later.generation = zeroblob(8)
                               AND later.boot_id IS NULL
                               AND later.sandbox_barrier = ?
                               AND later.workspace_barrier = ?
                           )
                     )",
                    params![
                        child_scope,
                        row.loser_rank,
                        sandbox_barrier,
                        closing_barrier
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| invalid())?;
            if non_purge_after {
                return Ok(false);
            }
            let latest_purge: Option<(String, Vec<u8>)> = db
                .query_row(
                    "SELECT r.operation, r.outcome
                     FROM mutation_receipts AS r
                     JOIN mutation_scopes AS child ON child.scope = r.scope
                     WHERE r.scope = ? AND r.admission_rank = child.admissions
                       AND r.terminal_rank = child.completions
                       AND r.action = 'purge_agent_slot'
                       AND r.sandbox_barrier = ? AND r.workspace_barrier = ?
                       AND r.generation = zeroblob(8) AND r.boot_id IS NULL AND r.state = 2",
                    params![child_scope, sandbox_barrier, closing_barrier],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some((purge_op, outcome)) = latest_purge else {
                return Ok(false);
            };
            verify_purge_receipt(&purge_op, &slot, &outcome)?;
            Ok(true)
        })
        .await
    }

    /// Corroborate slot absence during PurgeAgentSlot when conflict cleanup
    /// removed the loser's binding while the winning checkout still occupies
    /// the target path.
    pub(crate) async fn slot_purge_conflict_absent(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
        slot: &str,
        purge_operation: &str,
        loser_operation: &str,
        evidence: ConflictCleanupFence,
    ) -> Fenced<bool> {
        let workspace_id = workspace_id.to_owned();
        let slot = slot.to_owned();
        let purge_operation = purge_operation.to_owned();
        let loser_operation = loser_operation.to_owned();
        let current_generation = self.config.generation;
        self.with_mutation(permit, move |db, permit| {
            let MutationScope::AgentSlot {
                workspace: permit_workspace,
                slot: permit_slot,
            } = permit.scope()
            else {
                return Err(invalid());
            };
            if permit_workspace != &workspace_id || permit_slot != &slot {
                return Err(invalid());
            }
            if read_outcome(db, permit)?.0 != 1 {
                return Err(invalid());
            }
            if evidence.store_id != read_store_id(db)?
                || evidence.generation == 0
                || evidence.generation > current_generation
                || evidence.fence_scope != ConflictCleanupFenceScope::AgentSlot
                || evidence.fenced_at == 0
                || evidence.fenced_at > permit.accepted_fence()
                || evidence.originating_fence == 0
            {
                return Ok(false);
            }
            let Some(expected_rank) = evidence.admission_rank else {
                return Ok(false);
            };
            let [sandbox_barrier, workspace_barrier] = permit.scope().parent_barriers(db)?;
            if evidence.sandbox_barrier != sandbox_barrier
                || evidence.workspace_barrier != workspace_barrier
            {
                return Ok(false);
            }
            let child_scope = permit.scope().key()?;
            let purge_rank: Option<i64> = db
                .query_row(
                    "SELECT admission_rank
                     FROM mutation_receipts
                     WHERE scope = ? AND operation = ? AND action = 'purge_agent_slot'
                       AND sandbox_barrier = ? AND workspace_barrier = ?
                       AND generation = zeroblob(8) AND boot_id IS NULL AND state = 1",
                    params![
                        child_scope,
                        purge_operation,
                        sandbox_barrier,
                        workspace_barrier
                    ],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some(purge_rank) = purge_rank else {
                return Err(invalid());
            };
            let loser: Option<(Vec<u8>, i64)> = db
                .query_row(
                    "SELECT origin, admission_rank
                     FROM mutation_receipts
                     WHERE scope = ? AND operation = ? AND action = 'open_agent_complete'
                       AND sandbox_barrier = ? AND workspace_barrier = ?
                       AND state IN (1, 3)",
                    params![
                        child_scope,
                        loser_operation,
                        sandbox_barrier,
                        workspace_barrier
                    ],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some((origin, loser_rank)) = loser else {
                return Ok(false);
            };
            let r_origin = fence::decode(&origin)?;
            if evidence.originating_fence != r_origin
                || evidence.fenced_at < r_origin
                || expected_rank != loser_rank
                || loser_rank >= purge_rank
            {
                return Ok(false);
            }
            let disqualified: bool = db
                .query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM mutation_receipts AS other
                         WHERE other.scope = ?
                           AND (
                               (other.admission_rank > ?
                                AND NOT (
                                    other.operation = ?
                                    AND other.action = 'purge_agent_slot'
                                    AND other.state = 1
                                )
                                AND NOT (
                                    other.action = 'purge_agent_slot'
                                    AND other.state = 2
                                    AND other.generation = zeroblob(8)
                                    AND other.boot_id IS NULL
                                    AND other.sandbox_barrier = ?
                                    AND other.workspace_barrier = ?
                                ))
                               OR (
                                   other.state IN (1, 4)
                                   AND NOT (other.operation = ? AND other.state = 1)
                                   AND NOT (other.operation = ? AND other.state = 1)
                               )
                           )
                     )",
                    params![
                        child_scope,
                        loser_rank,
                        purge_operation,
                        sandbox_barrier,
                        workspace_barrier,
                        loser_operation,
                        purge_operation,
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| invalid())?;
            Ok(!disqualified)
        })
        .await
    }
}
