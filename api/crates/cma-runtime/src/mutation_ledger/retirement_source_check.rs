//! Compare a bounded archived selection with the exact current source columns.
//! These observations are not a complete-group proof or a mutation permit.
use cma_runtime::conflict_lineage::purge_identity;
use cma_runtime::indexed_deactivation_rules::inventory_context_matches;
use cma_runtime::mutation_receipt::started_receipt;
use cma_runtime::retirement_evidence::{
    bounded_receipt, bounded_sources, purge_boot, purge_owner, purge_stamps, purge_subject,
    purge_terminal, source_order,
};
use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mutation_ledger::{
    fence, ring::read_outcome, schema, Fenced, Mutation, MutationOutcome, MutationPermit,
    MutationScope,
};

use super::{invalid, validate, Auxiliary, Context, Ledger, Result, SourceRow, ROWS};

impl Ledger {
    /// Corroborate absence with the last completed child effect under the
    /// Workspace closure this permit owns. Started and indeterminate effects
    /// with surviving uncertainty disqualify the receipt. Unpublished
    /// worktree-conflict losers without a completed Purge receipt are verified
    /// separately via `Ledger::workspace_slot_conflict_absent`.
    // formal: core — Check the current Workspace removal and the exact retained purge receipt. | conflict_lineage::purge_identity
    pub(crate) async fn workspace_slot_absent(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
        slot: &str,
    ) -> Fenced<bool> {
        let workspace_id = workspace_id.to_owned();
        let slot = slot.to_owned();
        self.with_mutation(permit, move |db, permit| {
            let sandbox_barrier = permit.workspace_removal_barrier(&workspace_id)?;
            if !started_receipt(read_outcome(db, permit)?.0) {
                return Err(invalid());
            }
            let workspace_scope = permit.scope().key()?;
            let child_scope = MutationScope::AgentSlot {
                workspace: workspace_id,
                slot: slot.clone(),
            }
            .key()?;
            let retained: Option<(String, Vec<u8>)> = db
                .query_row(
                    "SELECT r.operation, r.outcome
                 FROM mutation_receipts AS r
                 JOIN mutation_scopes AS child ON child.scope = r.scope
                 JOIN mutation_scopes AS parent ON parent.scope = ?
                 WHERE r.scope = ? AND r.admission_rank = child.admissions
                   AND r.terminal_rank = child.completions
                   AND NOT EXISTS (
                       SELECT 1 FROM mutation_receipts AS pending
                       WHERE pending.scope = r.scope AND pending.state IN (1,4)
                   )
                   AND parent.blocked = 1 AND r.workspace_barrier = parent.barrier - 1
                   AND r.sandbox_barrier = ? AND r.action = 'purge_agent_slot'
                   AND r.generation = zeroblob(8) AND r.boot_id IS NULL AND r.state = 2",
                    params![workspace_scope, child_scope, sandbox_barrier],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| invalid())?;
            let Some((operation, outcome)) = retained else {
                return Ok(false);
            };
            let MutationOutcome::Completed { receipt } =
                serde_json::from_slice(&outcome).map_err(|_| invalid())?
            else {
                return Err(invalid());
            };
            let receipt: PurgeAgentSlotReceipt =
                serde_json::from_value(receipt).map_err(|_| invalid())?;
            if !purge_identity(&receipt.rt_op_id, &operation, receipt.slot.as_str(), &slot) {
                return Err(invalid());
            }
            Ok(true)
        })
        .await
    }

    /// Every page must use the original full inventory context. A changed
    /// store, generation, revision or page geometry refuses the comparison.
    /// Deactivation must repeat these checks inside its own source transaction
    /// under an owned writer hold; a successful read does not reserve the rows.
    pub(crate) async fn verify_retirement_sources(
        &self,
        expected: Context,
        rows: Vec<SourceRow>,
    ) -> Result<()> {
        self.verify()?;
        if rows.len() > ROWS {
            return Err(invalid());
        }
        let bytes = rows
            .iter()
            .try_fold(expected.bytes(), |total, row| total.checked_add(row.bytes()));
        if !bounded_sources(rows.len(), bytes) {
            return Err(invalid());
        }
        let config = self.config.clone();
        self.storage
            .call(move |db| {
                // Inspection failures must not enter Storage::call's mutating
                // emergency-reserve release path.
                let tx = db.transaction().map_err(|_| invalid())?;
                let current = Context::read(&tx, &config)?;
                if !inventory_context_matches(current.observed_fields(), expected.observed_fields()) {
                    return Err(invalid());
                }
                let mut previous: Option<(u8, Vec<u8>, String)> = None;
                for row in rows {
                    validate(&config, &row)?;
                    let ordering = row.ordering();
                    if previous.as_ref().is_some_and(|prior| {
                        !source_order(
                            (prior.0, &prior.1, prior.2.as_bytes()),
                            (ordering.0, &ordering.1, ordering.2.as_bytes()),
                        )
                    }) || !matches(&tx, &row)? {
                        return Err(invalid());
                    }
                    previous = Some(ordering);
                }
                tx.commit().map_err(|_| invalid())
            })
            .await
    }
}

// IS preserves NULL distinctions; BLOB comparison preserves exact raw bytes.
// No row contents are loaded or logged while comparing the active store.
pub(super) fn matches(db: &Connection, row: &SourceRow) -> Result<bool> {
    let result = match row {
        SourceRow::Operation { scope, id, identity, status, normal, record } => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM operations WHERE scope=? AND operation_id=?
             AND identity=? AND status=? AND normal=? AND record IS ?)",
            params![scope, id, identity, status, normal, record], |r| r.get(0)),
        SourceRow::Authority { scope, resource, high, records } => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM authority WHERE scope=? AND resource=?
             AND high_water=? AND present IS ? AND first_absent IS ? AND last_absent IS ?)",
            params![scope, resource, high, records[0], records[1], records[2]], |r| r.get(0)),
        SourceRow::Auxiliary(Auxiliary::Cleanup { scope, resource, available }) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM cleanup_budget WHERE scope=? AND resource=? AND available=?)",
            params![scope, resource, available], |r| r.get(0)),
        SourceRow::Auxiliary(Auxiliary::Scope { scope, pending, processes }) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM scope_budget WHERE scope=? AND pending=? AND processes=?)",
            params![scope, pending, processes], |r| r.get(0)),
        SourceRow::Auxiliary(Auxiliary::Process { scope, agent, cwd, home }) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM logical_processes WHERE scope=? AND agent=? AND cwd=? AND home=?)",
            params![scope, agent, cwd, home], |r| r.get(0)),
    };
    result.map_err(|_| invalid())
}

#[cfg(test)]
#[path = "retirement_source_tests.rs"]
mod tests;

/// A committed purge receipt and the authority observed in its SQLite snapshot.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoundedRetirementEvidence {
    store_id: String,
    scope: String,
    originating_fence: u64,
    observed_fence: u64,
    active_revision: u64,
    terminal_rank: u64,
    fingerprint: [u8; 32],
    generation: u64,
    boot_id: Option<String>,
    receipt: PurgeAgentSlotReceipt,
}

impl BoundedRetirementEvidence {
    // formal: no decision — Borrow the retained typed purge receipt.
    pub(crate) fn receipt(&self) -> &PurgeAgentSlotReceipt {
        &self.receipt
    }

    // formal: no decision — Return the decoded source revision.
    pub(crate) fn active_revision(&self) -> u64 {
        self.active_revision
    }

    // formal: core — Apply the compact receipt size bound after encoding. | retirement_evidence::bounded_receipt
    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if !bounded_receipt(bytes.len()) {
            return Err(invalid());
        }
        Ok(bytes)
    }

    /// Recheck immutable archive bytes against the independently pinned digest
    /// and operation binding after the source receipt has left the ring.
    // formal: core — Check length first, then compare every byte of the pinned digest and validate the decoded subject. | retirement_evidence::bounded_receipt
    pub(crate) fn decode_verified(
        bytes: &[u8],
        expected_sha256: &str,
        store_id: &str,
        mutation: &Mutation,
    ) -> Result<Self> {
        if !bounded_receipt(bytes.len())
            || !cma_runtime::enforcement::exact_bytes(
                format!("{:x}", Sha256::digest(bytes)).as_bytes(),
                expected_sha256.as_bytes(),
            )
        {
            return Err(invalid());
        }
        let evidence: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        evidence.validate(store_id, mutation)?;
        Ok(evidence)
    }

    // formal: core — Require the exact mutation and slot, current origin, terminal coordinates and boot binding. | retirement_evidence::purge_stamps
    fn validate(&self, store_id: &str, mutation: &Mutation) -> Result<()> {
        let MutationScope::AgentSlot { slot, .. } = &mutation.scope else {
            return Err(invalid());
        };
        let (_, boot_id) = mutation.lifetime.binding(fence::encode(self.generation))?;
        if !purge_owner(mutation.action, &self.store_id, store_id)
            || !purge_subject(&self.scope, &mutation.scope.key()?)
            || !purge_identity(
                &self.receipt.rt_op_id,
                &mutation.rt_op_id,
                self.receipt.slot.as_str(),
                slot,
            )
            || !cma_runtime::enforcement::exact_bytes(&self.fingerprint, &mutation.fingerprint)
            || !purge_stamps(
                self.originating_fence,
                mutation.originating_fence,
                self.observed_fence,
            )
            || !purge_terminal(self.generation, self.terminal_rank, self.active_revision)
            || !purge_boot(self.boot_id.as_deref(), boot_id)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Ledger {
    /// Inspect a retained terminal in one read-only transaction. The caller
    /// pins the original source store and request. Archive the encoded result
    /// and its digest before the operation's receipt can be evicted.
    // formal: core — Read the completed purge in one snapshot and validate its independent coordinates before commit. | retirement_evidence::purge_terminal
    pub(crate) async fn read_bounded_retirement_evidence(
        &self,
        store_id: String,
        mutation: Mutation,
    ) -> Result<BoundedRetirementEvidence> {
        self.verify()?;
        let scope = mutation.scope.key()?;
        let runtime_generation = self.config.generation;
        let (generation, boot_id) = mutation
            .lifetime
            .binding(fence::encode(runtime_generation))?;
        let boot_id = boot_id.map(str::to_owned);
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| invalid())?;
                schema::verify_schema(&tx).map_err(|_| invalid())?;
                let store = uuid::Uuid::parse_str(&store_id).map_err(|_| invalid())?;
                let (fence_bytes, revision, rank, outcome): (Vec<u8>, i64, i64, Vec<u8>) = tx
                    .query_row(
                        "SELECT s.current_fence,a.revision,r.terminal_rank,r.outcome
                     FROM mutation_receipts AS r JOIN mutation_scopes AS s USING (scope)
                     JOIN metadata AS m ON m.singleton=1
                     JOIN accounting AS a ON a.singleton=1
                     WHERE m.store_id=? AND m.generation=? AND r.scope=? AND r.operation=?
                         AND r.origin=? AND r.action=? AND r.fingerprint=?
                         AND r.generation=? AND r.boot_id IS ? AND r.state=2",
                        params![
                            store.as_bytes().as_slice(),
                            fence::encode(runtime_generation).as_slice(),
                            scope,
                            mutation.rt_op_id,
                            fence::encode(mutation.originating_fence).as_slice(),
                            mutation.action,
                            mutation.fingerprint.as_slice(),
                            generation.as_slice(),
                            boot_id,
                        ],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(|_| invalid())?;
                let MutationOutcome::Completed { receipt } =
                    serde_json::from_slice(&outcome).map_err(|_| invalid())?
                else {
                    return Err(invalid());
                };
                let receipt = serde_json::from_value(receipt).map_err(|_| invalid())?;
                let evidence = BoundedRetirementEvidence {
                    store_id,
                    scope,
                    originating_fence: mutation.originating_fence,
                    observed_fence: fence::decode(&fence_bytes)?,
                    active_revision: u64::try_from(revision).map_err(|_| invalid())?,
                    terminal_rank: u64::try_from(rank).map_err(|_| invalid())?,
                    fingerprint: mutation.fingerprint,
                    generation: runtime_generation,
                    boot_id,
                    receipt,
                };
                evidence.validate(&evidence.store_id, &mutation)?;
                tx.commit().map_err(|_| invalid())?;
                Ok(evidence)
            })
            .await
    }
}
