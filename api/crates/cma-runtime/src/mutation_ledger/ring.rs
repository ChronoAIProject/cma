//! Durable admission and completion order for the fenced runtime contract.
use std::path::Path;
use std::time::Instant;

use super::{
    fence, invalid, storage_error, Descendants, Ledger, MutationLifetime, MutationOutcome,
    MutationScope,
};
use crate::failure::{Result, RuntimeError};
use cma_runtime::admission::{mutation_envelope, receipt_admission};
use cma_runtime::enforcement::{ReplayAdmission, ReplayIdentity};
use cma_runtime::ledger_admission::{
    observed_ledger_replay, observed_receipt_admission, replay_receiver_plan, ReceiptAdmission,
    ReplayReceiver, StoredReceipt,
};
use cma_runtime::mutation_receipt::{
    completion_plan, retained_outcome, started_receipt, Completion,
};
use cma_runtime::permit_evidence::{
    permit_current, permit_generation, permit_open, permit_parents, permit_store, removal_barrier,
};
use cma_runtime_wire::wire::v4::MutationRefusal;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) const RECEIPTS_PER_SCOPE: i64 = 256;
const VACUUM_PAGES: i64 = 32;

pub(crate) type Fenced<T> = Result<std::result::Result<T, MutationRefusal>>;

#[derive(Clone, Debug)]
pub(crate) struct Mutation {
    pub(crate) scope: MutationScope,
    /// A static dispatch action, with separate names for forward and compensating effects.
    pub(crate) action: &'static str,
    pub(crate) rt_op_id: String,
    pub(crate) originating_fence: u64,
    /// Digest of the normalized immutable payload. Fence and credentials stay outside it.
    pub(crate) fingerprint: [u8; 32],
    pub(crate) descendants: Descendants,
    pub(crate) lifetime: MutationLifetime,
    /// Physical workspace name from the verified route or local slot binding.
    pub(crate) historical_workspace: Option<String>,
    pub(crate) historical_worktree: Option<String>,
}

/// Evidence for the accepted fence, store, generation, request and parent barriers.
#[derive(Clone, Debug)]
pub(crate) struct MutationPermit {
    pub(super) mutation: Mutation,
    pub(super) scope: String,
    fence: u64,
    generation: [u8; 8],
    store: Vec<u8>,
    parents: [i64; 2],
    pub(super) admission_rank: i64,
}

// formal: no decision — Project the distinct durable scope variants and all of their keys as borrowed strings.
fn permit_scope(scope: &MutationScope) -> (u8, &str, &str) {
    match scope {
        MutationScope::Sandbox => (0, "", ""),
        MutationScope::Credential => (1, "", ""),
        MutationScope::Workspace { workspace } => (2, workspace, ""),
        MutationScope::AgentSlot { workspace, slot } => (3, workspace, slot),
    }
}

impl MutationPermit {
    pub(crate) fn accepted_fence(&self) -> u64 {
        self.fence
    }
    pub(crate) fn originating_fence(&self) -> u64 {
        self.mutation.originating_fence
    }
    // formal: core — Borrow notice evidence and scope coordinates for the exact identity check. | permit_evidence::permit_open
    pub(crate) fn matches_open_notice(
        &self,
        operation: &str,
        origin: u64,
        scope: &MutationScope,
    ) -> bool {
        permit_open(
            self.mutation.action,
            &self.mutation.rt_op_id,
            operation,
            self.mutation.originating_fence,
            origin,
            permit_scope(&self.mutation.scope),
            permit_scope(scope),
        )
    }

    pub(crate) fn scope(&self) -> &MutationScope {
        &self.mutation.scope
    }

    // formal: core — Extract the workspace variant, stable descendant code and lifetime tag before projecting the recorded sandbox barrier. | permit_evidence::removal_barrier
    pub(super) fn workspace_removal_barrier(&self, workspace_id: &str) -> Result<i64> {
        let workspace = match &self.mutation.scope {
            MutationScope::Workspace { workspace } => Some(workspace.as_str()),
            _ => None,
        };
        removal_barrier(
            workspace,
            workspace_id,
            self.mutation.action,
            self.mutation.descendants.value(),
            matches!(self.mutation.lifetime, MutationLifetime::Home),
            self.parents,
        )
        .ok_or_else(invalid)
    }

    pub(super) fn observe(
        &self,
        phase: &'static str,
        new: bool,
        rank: Option<i64>,
        evicted: usize,
        started: Instant,
    ) {
        super::observation::checkpoint(
            (&self.scope, &self.mutation, self.fence, self.admission_rank),
            phase,
            new,
            rank,
            evicted,
            started,
        );
    }
}

#[derive(Debug)]
pub(crate) enum MutationEntry {
    New,
    Started,
    Settled(MutationOutcome),
}

impl Ledger {
    // Publish final renames, registrations and other short synchronous effects
    // on the writer with their permit check in the same serialized callback.
    // formal: core — Invoke the supplied SQLite effect only while the held receipt permits publication. | mutation_receipt::started_receipt
    pub(crate) async fn publish_mutation<T: Send + 'static>(
        &self,
        permit: &MutationPermit,
        publish: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Fenced<T> {
        self.with_mutation(permit, move |db, permit| {
            if !started_receipt(read_outcome(db, permit)?.0) {
                return Err(invalid());
            }
            publish()
        })
        .await
    }

    pub(crate) async fn finish_mutation(
        &self,
        permit: &MutationPermit,
        outcome: MutationOutcome,
    ) -> Fenced<()> {
        let bytes = outcome.encode()?;
        let start = Instant::now();
        match self
            .with_mutation(permit, move |db, permit| finish(db, permit, outcome, bytes))
            .await?
        {
            Ok((new, rank, evicted)) => {
                permit.observe("finish", new, rank, evicted, start);
                Ok(Ok(()))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    // formal: core — Revalidate generation, admitted fence, historical reconciliation, store, parent barriers and workspace ownership in writer order. | permit_evidence::permit_parents
    pub(super) async fn with_mutation<T: Send + 'static>(
        &self,
        permit: &MutationPermit,
        work: impl FnOnce(&Connection, &MutationPermit) -> Result<T> + Send + 'static,
    ) -> Fenced<T> {
        self.verify()?;
        if !permit_generation(permit.generation, fence::encode(self.config.generation)) {
            return Err(generation_changed());
        }
        let permit = permit.clone();
        let home = self.config.home.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                match fence::check_admission(&tx, &permit.scope, permit.fence, &permit.mutation)? {
                    Err(refusal) => return Ok(Err(refusal)),
                    Ok((current, historical)) if permit_current(current, permit.fence) => {
                        historical.require_reconciled(&tx, &home, &permit.mutation)?;
                    }
                    Ok(_) => return Err(invalid()),
                }
                if !permit_store(&store_id(&tx)?, &permit.store) {
                    return Err(invalid());
                }
                if !permit_parents(permit.mutation.scope.parent_barriers(&tx)?, permit.parents) {
                    return Err(fence::parent_superseded());
                }
                fence::verify_workspace_admission(
                    &tx,
                    &permit.mutation,
                    &permit.scope,
                    permit.admission_rank,
                )?;
                let value = work(&tx, &permit)?;
                tx.commit().map_err(|_| storage_error())?;
                Ok(Ok(value))
            })
            .await
    }

    /// Called by maintenance outside the mutation reply path.
    pub(crate) async fn reclaim_receipt_pages(&self) -> Result<()> {
        self.verify()?;
        self.storage
            .call(|db| {
                db.pragma_update(None, "incremental_vacuum", VACUUM_PAGES)
                    .map_err(|_| storage_error())
            })
            .await
    }
}

// formal: core — Execute the SQLite admission and receiver plans. The same observed receipt selects the replay branch and its rank. | ledger_admission::observed_receipt_admission
pub(super) fn admit(
    db: &Connection,
    require_reserve: impl Fn() -> Result<()>,
    home: &Path,
    generation: [u8; 8],
    scope: String,
    accepted: u64,
    mutation: Mutation,
) -> Fenced<(MutationPermit, bool)> {
    if !mutation_envelope(
        mutation.originating_fence,
        accepted,
        mutation.rt_op_id.as_bytes(),
        mutation.action.len(),
    ) {
        return Err(invalid());
    }
    let (current, historical) = match fence::check_admission(db, &scope, accepted, &mutation)? {
        Ok(entry) => entry,
        Err(refusal) => return Ok(Err(refusal)),
    };
    historical.require_reconciled(db, home, &mutation)?;
    let parents = mutation.scope.parent_barriers(db)?;
    let stored = identity(db, &mutation.rt_op_id)?;
    let admission = observed_receipt_admission(&stored);
    let new = matches!(admission, ReceiptAdmission::Fresh);
    let origin = fence::encode(mutation.originating_fence);
    let (binding, boot_id) = mutation.lifetime.binding(generation)?;
    let horizon = if let ReceiptAdmission::Replay(stored) = admission {
        match observed_ledger_replay(
            ReplayIdentity {
                scope: stored.scope.as_bytes(),
                action: stored.action.as_bytes(),
                origin: &stored.origin,
                fingerprint: &stored.fingerprint,
                descendants: stored.descendants,
            },
            ReplayIdentity {
                scope: scope.as_bytes(),
                action: mutation.action.as_bytes(),
                origin: &origin,
                fingerprint: &mutation.fingerprint,
                descendants: mutation.descendants.value(),
            },
            stored.parents,
            parents,
        ) {
            ReplayAdmission::Mismatch => {
                return Err(RuntimeError::rejected(
                    "runtime_mutation_replay_mismatch",
                    "mutation replay differs from its original admission",
                ))
            }
            ReplayAdmission::Superseded => return Err(fence::parent_superseded()),
            ReplayAdmission::Current => {}
        }
        match replay_receiver_plan(
            matches!(mutation.scope, MutationScope::Sandbox),
            mutation.action.as_bytes(),
            accepted,
            current,
            (&stored.generation, stored.boot_id.as_deref()),
            (&binding, boot_id),
        ) {
            ReplayReceiver::Retain => {}
            ReplayReceiver::Refuse => return Err(generation_changed()),
            ReplayReceiver::Rebind => fence::rebind_receiver(
                db,
                &scope,
                &mutation.rt_op_id,
                (&binding, boot_id),
                stored.state,
                &require_reserve,
            )?,
        }
        fence::verify_workspace_admission(db, &mutation, &scope, stored.rank)?;
        None
    } else {
        let watermark: Option<Vec<u8>> = db
            .query_row(
                "SELECT origin FROM mutation_origins WHERE scope=? AND action=?",
                params![scope, mutation.action],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| storage_error())?;
        watermark.as_deref().map(fence::decode).transpose()?
    };
    let (admitted, barrier) = receipt_admission(
        new,
        mutation.originating_fence,
        horizon,
        mutation.descendants,
    )
    .ok_or_else(|| {
        RuntimeError::rejected(
            "runtime_mutation_receipt_evicted",
            "the original mutation is below the durable replay horizon",
        )
    })?;
    if new {
        require_reserve()?;
    }
    let current_rank = db.query_row(
        "INSERT INTO mutation_scopes(scope,current_fence,admissions,barrier,blocked) VALUES (?,?,?,?,?)
         ON CONFLICT(scope) DO UPDATE SET current_fence=excluded.current_fence,
           admissions=admissions+excluded.admissions, barrier=barrier+excluded.barrier,
           blocked=max(blocked,excluded.blocked) RETURNING admissions",
        params![scope, fence::encode(accepted).as_slice(), admitted, barrier, barrier],
        |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if new {
        db.execute(
            "INSERT INTO mutation_origins VALUES (?,?,?) ON CONFLICT(scope,action)
             DO UPDATE SET origin=excluded.origin",
            params![scope, mutation.action, origin.as_slice()],
        )
        .map_err(|_| storage_error())?;
        db.execute(
            "INSERT INTO mutation_receipts
                (scope,operation,action,origin,fingerprint,sandbox_barrier,workspace_barrier,generation,boot_id,admission_rank,descendants)
             VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![scope, mutation.rt_op_id, mutation.action, origin.as_slice(), mutation.fingerprint.as_slice(),
                parents[0], parents[1], binding.as_slice(), boot_id, current_rank, mutation.descendants.value()],
        ).map_err(|_| storage_error())?;
    }
    let admission_rank = admission.rank(current_rank);
    let permit = MutationPermit {
        mutation,
        scope,
        fence: accepted,
        generation,
        store: store_id(db)?,
        parents,
        admission_rank,
    };
    Ok(Ok((permit, new)))
}

fn identity(db: &Connection, id: &str) -> Result<Option<StoredReceipt>> {
    db.query_row(
        "SELECT scope,action,origin,fingerprint,sandbox_barrier,workspace_barrier,generation,boot_id,admission_rank,descendants,state
         FROM mutation_receipts WHERE operation=?",
        [id],
        |row| Ok(StoredReceipt {
            scope: row.get(0)?, action: row.get(1)?, origin: row.get(2)?, fingerprint: row.get(3)?,
            parents: [row.get(4)?, row.get(5)?], generation: row.get(6)?, boot_id: row.get(7)?, rank: row.get(8)?, descendants: row.get(9)?, state: row.get(10)?,
        }),
    ).optional().map_err(|_| storage_error())
}

fn store_id(db: &Connection) -> Result<Vec<u8>> {
    db.query_row("SELECT store_id FROM metadata WHERE singleton=1", [], |r| {
        r.get(0)
    })
    .map_err(|_| storage_error())
}

fn generation_changed() -> RuntimeError {
    RuntimeError::rejected(
        "runtime_mutation_runtime_changed",
        "the original mutation belongs to another runtime generation or boot",
    )
}

// formal: core — Decode the optional JSON outcome and compare its state against the exact retained row. | mutation_receipt::retained_outcome
pub(super) fn read_outcome(
    db: &Connection,
    permit: &MutationPermit,
) -> Result<(i64, Option<MutationOutcome>)> {
    let row: Option<(i64, Option<Vec<u8>>)> = db.query_row(
        "SELECT state,outcome FROM mutation_receipts WHERE scope=? AND operation=? AND admission_rank=?",
        params![permit.scope, permit.mutation.rt_op_id, permit.admission_rank],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(|_| storage_error())?;
    let (state, bytes) = row.ok_or_else(|| {
        RuntimeError::rejected(
            "runtime_mutation_receipt_evicted",
            "the original mutation receipt is no longer retained",
        )
    })?;
    let outcome: Option<MutationOutcome> = bytes
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| invalid()))
        .transpose()?;
    if !retained_outcome(state, outcome.as_ref().map(MutationOutcome::state)) {
        return Err(invalid());
    }
    Ok((state, outcome))
}

// formal: core — Run the ordered receipt plan on the permit scope within the SQLite writer transaction. | mutation_receipt::completion_plan
pub(super) fn finish(
    db: &Connection,
    permit: &MutationPermit,
    outcome: MutationOutcome,
    bytes: Vec<u8>,
) -> Result<(bool, Option<i64>, usize)> {
    let (state, prior) = read_outcome(db, permit)?;
    let incoming = outcome.state();
    let plan = completion_plan(state, incoming, permit.mutation.descendants);
    let rank = match plan {
        Completion::ComparePrior => {
            return if prior.as_ref().is_some_and(|p| p.matches_finish(&outcome)) {
                Ok((false, None, 0))
            } else {
                Err(invalid())
            };
        }
        Completion::Persist => None,
        Completion::RankAndEvict | Completion::RankUnblockAndEvict => {
            let rank: i64 = db.query_row(
                "UPDATE mutation_scopes SET completions=completions+1 WHERE scope=? RETURNING completions",
                [&permit.scope],
                |row| row.get(0),
            ).map_err(|_| storage_error())?;
            Some(rank)
        }
    };
    db.execute(
        "UPDATE mutation_receipts SET state=?,terminal_rank=?,outcome=? WHERE scope=? AND operation=?",
        params![incoming, rank, bytes, permit.scope, permit.mutation.rt_op_id],
    ).map_err(|_| storage_error())?;
    if plan == Completion::RankUnblockAndEvict {
        db.execute(
            "UPDATE mutation_scopes SET blocked=0 WHERE scope=?",
            [&permit.scope],
        )
        .map_err(|_| storage_error())?;
    }
    let evicted = if matches!(
        plan,
        Completion::RankAndEvict | Completion::RankUnblockAndEvict
    ) {
        super::journal::evict_terminals(db, &permit.scope)?
    } else {
        0
    };
    super::budget::revision(db)?;
    Ok((true, rank, evicted))
}
