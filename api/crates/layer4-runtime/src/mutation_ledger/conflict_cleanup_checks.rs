//! Fenced ledger absence checks for worktree-conflict cleanup evidence during
//! scoped Workspace removal and PurgeAgentSlot replay.
use rusqlite::{params, Connection, OptionalExtension};

use super::conflict_cleanup_evidence::{
    read_store_id, verify_purge_receipt, ConflictCleanupFence, ConflictCleanupFenceScope,
};
use super::{
    fence, invalid,
    ring::{read_outcome, RECEIPTS_PER_SCOPE},
    Fenced, Ledger, MutationOutcome, MutationPermit, MutationScope,
};
use crate::failure::Result;

struct ConflictAbsentRow {
    origin: Vec<u8>,
    sandbox_barrier: i64,
    workspace_barrier: i64,
    loser_rank: i64,
    child_fence: Vec<u8>,
    child_admissions: i64,
    child_completions: i64,
    parent_barrier: i64,
}

struct LaterSlotReceipt {
    operation: String,
    action: String,
    origin: Vec<u8>,
    sandbox_barrier: i64,
    workspace_barrier: i64,
    generation: Vec<u8>,
    boot_id: Option<String>,
    admission_rank: i64,
    state: i64,
    terminal_rank: Option<i64>,
    outcome: Option<Vec<u8>>,
}

struct LaterReceiptExpectation<'a> {
    store_id: &'a str,
    current_generation: u64,
    workspace_id: &'a str,
    slot: &'a str,
    sandbox_barrier: i64,
    workspace_barrier: i64,
    max_fence: u64,
    active_purge_operation: Option<&'a str>,
}

fn load_later_slot_receipts(
    db: &Connection,
    child_scope: &str,
    loser_rank: i64,
    child_admissions: i64,
    limit: i64,
) -> Result<Option<Vec<LaterSlotReceipt>>> {
    let expected_count = child_admissions
        .checked_sub(loser_rank)
        .ok_or_else(invalid)?;
    if expected_count < 0 || expected_count > limit {
        return Ok(None);
    }
    if expected_count == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut statement = db
        .prepare(
            "SELECT operation, action, origin, sandbox_barrier, workspace_barrier,
                    generation, boot_id, admission_rank, state, terminal_rank, outcome
             FROM mutation_receipts
             WHERE scope = ? AND admission_rank > ?
             ORDER BY admission_rank ASC",
        )
        .map_err(|_| invalid())?;
    let rows = statement
        .query_map(params![child_scope, loser_rank], |row| {
            Ok(LaterSlotReceipt {
                operation: row.get(0)?,
                action: row.get(1)?,
                origin: row.get(2)?,
                sandbox_barrier: row.get(3)?,
                workspace_barrier: row.get(4)?,
                generation: row.get(5)?,
                boot_id: row.get(6)?,
                admission_rank: row.get(7)?,
                state: row.get(8)?,
                terminal_rank: row.get(9)?,
                outcome: row.get(10)?,
            })
        })
        .map_err(|_| invalid())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| invalid())?;
    if i64::try_from(rows.len()).map_err(|_| invalid())? != expected_count {
        return Ok(None);
    }
    for (index, row) in rows.iter().enumerate() {
        let offset = i64::try_from(index).map_err(|_| invalid())?;
        let expected_rank = loser_rank
            .checked_add(1)
            .and_then(|rank| rank.checked_add(offset))
            .ok_or_else(invalid)?;
        if row.admission_rank != expected_rank {
            return Ok(None);
        }
    }
    Ok(Some(rows))
}

fn later_receipt_preserves_conflict_absence(
    row: &LaterSlotReceipt,
    expected: &LaterReceiptExpectation<'_>,
) -> Result<bool> {
    if row.sandbox_barrier != expected.sandbox_barrier
        || row.workspace_barrier != expected.workspace_barrier
    {
        return Ok(false);
    }
    if expected
        .active_purge_operation
        .is_some_and(|purge_op| row.operation == purge_op)
    {
        return Ok(row.action == "purge_agent_slot"
            && row.state == 1
            && row.terminal_rank.is_none()
            && row.outcome.is_none()
            && row.generation.as_slice() == [0u8; 8]
            && row.boot_id.is_none());
    }
    match (row.action.as_str(), row.state) {
        ("purge_agent_slot", 2) => {
            if row.generation.as_slice() != [0u8; 8]
                || row.boot_id.is_some()
                || row.terminal_rank.is_none()
            {
                return Ok(false);
            }
            let Some(outcome) = row.outcome.as_deref() else {
                return Ok(false);
            };
            verify_purge_receipt(&row.operation, expected.slot, outcome)?;
            Ok(true)
        }
        ("open_agent_complete", 3) => {
            if row.terminal_rank.is_none() {
                return Ok(false);
            }
            let Some(outcome) = row.outcome.as_deref() else {
                return Ok(false);
            };
            verify_pre_binding_refusal(row, outcome, expected)
        }
        _ => Ok(false),
    }
}

fn verify_pre_binding_refusal(
    row: &LaterSlotReceipt,
    outcome: &[u8],
    expected: &LaterReceiptExpectation<'_>,
) -> Result<bool> {
    let parsed: MutationOutcome = serde_json::from_slice(outcome).map_err(|_| invalid())?;
    let MutationOutcome::PreBindingRefused { provenance, .. } = parsed else {
        return Ok(false);
    };
    if provenance.validate().is_err() {
        return Ok(false);
    }
    let row_origin = fence::decode(&row.origin)?;
    let generation_matches = if row.generation.as_slice() == [0u8; 8] {
        row.boot_id.is_none()
    } else {
        row.boot_id.is_some() && fence::decode(&row.generation)? == provenance.generation
    };
    Ok(generation_matches
        && provenance.store_id == expected.store_id
        && provenance.generation > 0
        && provenance.generation <= expected.current_generation
        && provenance.workspace_id == expected.workspace_id
        && provenance.slot_id == expected.slot
        && provenance.operation == row.operation
        && provenance.originating_fence == row_origin
        && provenance.fenced_at >= row_origin
        && provenance.fenced_at <= expected.max_fence
        && provenance.sandbox_barrier == expected.sandbox_barrier
        && provenance.workspace_barrier == expected.workspace_barrier
        && provenance.admission_rank == row.admission_rank)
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
            let store_id = read_store_id(db)?;
            if evidence.store_id != store_id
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
                workspace: workspace_id.clone(),
                slot: slot.clone(),
            }
            .key()?;
            let row = db
                .query_row(
                    "SELECT r.origin, r.sandbox_barrier, r.workspace_barrier, r.admission_rank,
                            child.current_fence, child.admissions, child.completions,
                            parent.barrier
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
                            child_completions: row.get(6)?,
                            parent_barrier: row.get(7)?,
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
            // If admissions followed the conflict loser, every subsequent entry
            // must be retained and be either a completed PurgeAgentSlot receipt
            // or a verified fenced pre-binding no-change Open refusal under the
            // same Workspace barrier.
            let closing_barrier = row.parent_barrier - 1;
            let Some(later) = load_later_slot_receipts(
                db,
                &child_scope,
                row.loser_rank,
                row.child_admissions,
                RECEIPTS_PER_SCOPE,
            )?
            else {
                return Ok(false);
            };
            let expected = LaterReceiptExpectation {
                store_id: &store_id,
                current_generation,
                workspace_id: &workspace_id,
                slot: &slot,
                sandbox_barrier,
                workspace_barrier: closing_barrier,
                max_fence: child_fence,
                active_purge_operation: None,
            };
            for entry in &later {
                if !later_receipt_preserves_conflict_absence(entry, &expected)? {
                    return Ok(false);
                }
            }
            Ok(later.iter().filter_map(|entry| entry.terminal_rank).max()
                == Some(row.child_completions))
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
            let store_id = read_store_id(db)?;
            if evidence.store_id != store_id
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
            let purge_row: Option<(i64, i64)> = db
                .query_row(
                    "SELECT r.admission_rank, child.admissions
                     FROM mutation_receipts AS r
                     JOIN mutation_scopes AS child ON child.scope = r.scope
                     WHERE r.scope = ? AND r.operation = ? AND r.action = 'purge_agent_slot'
                       AND r.sandbox_barrier = ? AND r.workspace_barrier = ?
                       AND r.generation = zeroblob(8) AND r.boot_id IS NULL AND r.state = 1",
                    params![
                        child_scope,
                        purge_operation,
                        sandbox_barrier,
                        workspace_barrier
                    ],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some((purge_rank, child_admissions)) = purge_row else {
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
            let has_other_pending: bool = db
                .query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM mutation_receipts AS other
                         WHERE other.scope = ?
                           AND other.state IN (1, 4)
                           AND NOT (other.operation = ? AND other.state = 1)
                           AND NOT (other.operation = ? AND other.state = 1)
                     )",
                    params![child_scope, loser_operation, purge_operation],
                    |row| row.get(0),
                )
                .map_err(|_| invalid())?;
            if has_other_pending {
                return Ok(false);
            }
            let Some(later) = load_later_slot_receipts(
                db,
                &child_scope,
                loser_rank,
                child_admissions,
                RECEIPTS_PER_SCOPE + 1,
            )?
            else {
                return Ok(false);
            };
            let expected = LaterReceiptExpectation {
                store_id: &store_id,
                current_generation,
                workspace_id: &workspace_id,
                slot: &slot,
                sandbox_barrier,
                workspace_barrier,
                max_fence: permit.accepted_fence(),
                active_purge_operation: Some(&purge_operation),
            };
            let mut saw_active_purge = false;
            for entry in &later {
                if !later_receipt_preserves_conflict_absence(entry, &expected)? {
                    return Ok(false);
                }
                if entry.operation == purge_operation && entry.admission_rank == purge_rank {
                    saw_active_purge = true;
                }
            }
            Ok(saw_active_purge)
        })
        .await
    }
}
