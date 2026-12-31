//! Fenced ledger absence checks for worktree-conflict cleanup evidence during
//! scoped Workspace removal and PurgeAgentSlot replay.
use cma_runtime::conflict_capture::{self as capture, FenceLimit};
use cma_runtime::conflict_lineage::{self as lineage, Admission, Evidence, Window};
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

// formal: core — Read the ordered SQLite suffix and pass actual row ranks and offsets to the contiguity check. | conflict_lineage::history_window
fn load_later_slot_receipts(
    db: &Connection,
    child_scope: &str,
    loser_rank: i64,
    child_admissions: i64,
    limit: i64,
) -> Result<Option<Vec<LaterSlotReceipt>>> {
    let expected_count = match lineage::history_window(loser_rank, child_admissions, limit) {
        Window::Invalid => return Err(invalid()),
        Window::Refuse => return Ok(None),
        Window::Empty => return Ok(Some(Vec::new())),
        Window::Read(count) => count,
    };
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
    if !lineage::history_length(
        i64::try_from(rows.len()).map_err(|_| invalid())?,
        expected_count,
    ) {
        return Ok(None);
    }
    for (index, row) in rows.iter().enumerate() {
        let offset = i64::try_from(index).map_err(|_| invalid())?;
        if !lineage::admission_at(loser_rank, offset, row.admission_rank).ok_or_else(invalid)? {
            return Ok(None);
        }
    }
    Ok(Some(rows))
}

// formal: core — Dispatch only the requested payload decoder and preserve its exact invalid-evidence error. | conflict_lineage::later_evidence
fn later_receipt_preserves_conflict_absence(
    row: &LaterSlotReceipt,
    expected: &LaterReceiptExpectation<'_>,
) -> Result<bool> {
    let admission = Admission {
        operation: &row.operation,
        action: &row.action,
        sandbox_barrier: row.sandbox_barrier,
        workspace_barrier: row.workspace_barrier,
        generation: &row.generation,
        boot_id: row.boot_id.as_deref(),
        state: row.state,
        terminal_rank: row.terminal_rank,
        outcome: row.outcome.as_deref(),
    };
    match lineage::later_evidence(
        admission,
        (expected.sandbox_barrier, expected.workspace_barrier),
        expected.active_purge_operation,
    ) {
        Evidence::Reject => Ok(false),
        Evidence::Pending => Ok(true),
        Evidence::DecodePurge => {
            verify_purge_receipt(
                &row.operation,
                expected.slot,
                row.outcome.as_deref().ok_or_else(invalid)?,
            )?;
            Ok(true)
        }
        Evidence::DecodeRefusal => {
            verify_pre_binding_refusal(row, row.outcome.as_deref().ok_or_else(invalid)?, expected)
        }
    }
}

// formal: core — Parse and validate the durable fence before binding it to this receipt and the held scope. | conflict_lineage::refusal_matches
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
    let generation_matches = lineage::boot_lineage(
        &row.generation,
        row.boot_id.as_deref(),
        provenance.generation,
    )
    .ok_or_else(invalid)?;
    Ok(generation_matches
        && lineage::refusal_matches(
            provenance.view(),
            (expected.store_id, expected.workspace_id, expected.slot),
            (
                &row.operation,
                row_origin,
                expected.sandbox_barrier,
                expected.workspace_barrier,
                row.admission_rank,
            ),
            (expected.current_generation, expected.max_fence),
        ))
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
            if !capture::evidence_writable(read_outcome(db, permit)?.0) {
                return Err(invalid());
            }
            let store_id = read_store_id(db)?;
            if !lineage::cleanup_origin(
                &evidence.store_id,
                &store_id,
                evidence.generation,
                current_generation,
                evidence.fenced_at,
                evidence.originating_fence,
            ) {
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
            let upper = match evidence.fence_scope {
                ConflictCleanupFenceScope::AgentSlot => FenceLimit::AgentSlot(child_fence),
                ConflictCleanupFenceScope::Workspace => {
                    FenceLimit::Workspace(permit.accepted_fence())
                }
            };
            if !capture::workspace_lineage(
                (
                    evidence.originating_fence,
                    evidence.fenced_at,
                    evidence.sandbox_barrier,
                    evidence.workspace_barrier,
                    Some(expected_rank),
                ),
                (
                    r_origin,
                    row.sandbox_barrier,
                    row.workspace_barrier,
                    row.loser_rank,
                ),
                upper,
            ) {
                return Ok(false);
            }
            if capture::last_admission(row.loser_rank, row.child_admissions) {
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
            let ranks = later
                .iter()
                .flat_map(|row| row.terminal_rank)
                .collect::<Vec<_>>();
            Ok(capture::completion_witness(&ranks, row.child_completions))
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
            if !lineage::permit_coordinates(permit_workspace, permit_slot, &workspace_id, &slot) {
                return Err(invalid());
            }
            if !capture::evidence_writable(read_outcome(db, permit)?.0) {
                return Err(invalid());
            }
            let store_id = read_store_id(db)?;
            if !lineage::cleanup_origin(
                &evidence.store_id,
                &store_id,
                evidence.generation,
                current_generation,
                evidence.fenced_at,
                evidence.originating_fence,
            ) || !capture::purge_ceiling(
                evidence.fenced_at,
                match evidence.fence_scope {
                    ConflictCleanupFenceScope::AgentSlot => {
                        FenceLimit::AgentSlot(permit.accepted_fence())
                    }
                    ConflictCleanupFenceScope::Workspace => {
                        FenceLimit::Workspace(permit.accepted_fence())
                    }
                },
            ) {
                return Ok(false);
            }
            let Some(expected_rank) = evidence.admission_rank else {
                return Ok(false);
            };
            let [sandbox_barrier, workspace_barrier] = permit.scope().parent_barriers(db)?;
            if !lineage::matching_barriers(
                evidence.sandbox_barrier,
                evidence.workspace_barrier,
                (sandbox_barrier, workspace_barrier),
            ) {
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
            if !lineage::purge_lineage(
                evidence.originating_fence,
                r_origin,
                evidence.fenced_at,
                expected_rank,
                loser_rank,
                purge_rank,
            ) {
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
                if lineage::active_purge(
                    &entry.operation,
                    &purge_operation,
                    entry.admission_rank,
                    purge_rank,
                ) {
                    saw_active_purge = true;
                }
            }
            Ok(saw_active_purge)
        })
        .await
    }
}
