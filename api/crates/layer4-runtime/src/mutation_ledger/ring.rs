//! Durable admission and completion order for the fenced runtime contract.
use std::path::Path;
use std::time::Instant;

use layer3_adapter::wire::v4::MutationRefusal;
use rusqlite::{params, Connection, OptionalExtension};

use super::{
    fence, invalid, storage_error, Descendants, Ledger, MutationLifetime, MutationOutcome,
    MutationScope,
};
use crate::failure::{Result, RuntimeError};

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

/// A permit is scoped to the accepted fence, store incarnation, runtime generation,
/// original request and parent barriers. A newer authority must obtain its own.
#[derive(Clone, Debug)]
pub(crate) struct MutationPermit {
    mutation: Mutation,
    scope: String,
    fence: u64,
    generation: [u8; 8],
    store: Vec<u8>,
    parents: [i64; 2],
    admission_rank: i64,
}

impl MutationPermit {
    pub(crate) fn accepted_fence(&self) -> u64 {
        self.fence
    }

    pub(crate) fn scope(&self) -> &MutationScope {
        &self.mutation.scope
    }

    pub(super) fn workspace_removal_barrier(&self, workspace_id: &str) -> Result<i64> {
        match &self.mutation.scope {
            MutationScope::Workspace { workspace }
                if workspace == workspace_id
                    && self.mutation.action == "remove_workspace"
                    && self.mutation.descendants == Descendants::Invalidate
                    && matches!(self.mutation.lifetime, MutationLifetime::Home) =>
            {
                Ok(self.parents[0])
            }
            _ => Err(invalid()),
        }
    }

    fn observe(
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

struct StoredIdentity {
    scope: String,
    action: String,
    origin: Vec<u8>,
    fingerprint: Vec<u8>,
    parents: [i64; 2],
    generation: Vec<u8>,
    boot_id: Option<String>,
    rank: i64,
    descendants: i64,
}

impl Ledger {
    pub(crate) async fn admit_mutation(
        &self,
        authority_fence: u64,
        mutation: Mutation,
    ) -> Fenced<MutationPermit> {
        self.verify()?;
        let scope = mutation.scope.key()?;
        let generation = fence::encode(self.config.generation);
        let directory = self.directory.clone();
        let home = self.config.home.clone();
        self.storage
            .call(move |db| {
                let start = Instant::now();
                let tx = db.transaction().map_err(|_| storage_error())?;
                let result = admit(
                    &tx,
                    &directory,
                    &home,
                    generation,
                    scope,
                    authority_fence,
                    mutation,
                )?;
                if let Ok((permit, new)) = result {
                    super::budget::revision(&tx)?;
                    tx.commit().map_err(|_| storage_error())?;
                    permit.observe("admit", new, None, 0, start);
                    return Ok(Ok(permit));
                }
                Ok(result.map(|(permit, _)| permit))
            })
            .await
    }

    pub(crate) async fn begin_mutation(&self, permit: &MutationPermit) -> Fenced<MutationEntry> {
        let start = Instant::now();
        let result = self
            .with_mutation(permit, |db, permit| {
                let state = read_outcome(db, permit)?;
                let entry = match state {
                    (0, None) => {
                        db.execute(
                            "UPDATE mutation_receipts SET state=1 WHERE scope=? AND operation=?",
                            params![permit.scope, permit.mutation.rt_op_id],
                        )
                        .map_err(|_| storage_error())?;
                        super::budget::revision(db)?;
                        MutationEntry::New
                    }
                    (1, None) => MutationEntry::Started,
                    (2..=4, Some(outcome)) => MutationEntry::Settled(outcome),
                    _ => return Err(invalid()),
                };
                Ok(entry)
            })
            .await?;
        if let Ok(entry) = &result {
            permit.observe("begin", matches!(entry, MutationEntry::New), None, 0, start);
        }
        Ok(result)
    }

    // Publish final renames, registrations and other short synchronous effects
    // on the writer with their permit check in the same serialized callback.
    pub(crate) async fn publish_mutation<T: Send + 'static>(
        &self,
        permit: &MutationPermit,
        publish: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Fenced<T> {
        self.with_mutation(permit, move |db, permit| {
            if read_outcome(db, permit)?.0 != 1 {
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

    pub(super) async fn with_mutation<T: Send + 'static>(
        &self,
        permit: &MutationPermit,
        work: impl FnOnce(&Connection, &MutationPermit) -> Result<T> + Send + 'static,
    ) -> Fenced<T> {
        self.verify()?;
        if permit.generation != fence::encode(self.config.generation) {
            return Err(generation_changed());
        }
        let permit = permit.clone();
        let home = self.config.home.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                match fence::check_fence(&tx, &permit.scope, permit.fence)? {
                    Err(refusal) => return Ok(Err(refusal)),
                    Ok(current) if current != permit.fence => return Err(invalid()),
                    Ok(_) => {}
                }
                let historical = super::authority::historical(&tx, &home, &permit.mutation)?;
                if permit.fence < historical.fence {
                    return Ok(Err(MutationRefusal::StaleFence {
                        current_fence: historical.fence,
                    }));
                }
                historical.require_reconciled()?;
                if store_id(&tx)? != permit.store {
                    return Err(invalid());
                }
                if permit.mutation.scope.parent_barriers(&tx)? != permit.parents {
                    return Err(fence::parent_superseded());
                }
                fence::verify_workspace_closure(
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

fn admit(
    db: &Connection,
    directory: &Path,
    home: &Path,
    generation: [u8; 8],
    scope: String,
    accepted: u64,
    mutation: Mutation,
) -> Fenced<(MutationPermit, bool)> {
    if accepted == 0
        || mutation.originating_fence == 0
        || mutation.originating_fence > accepted
        || mutation.rt_op_id.len() != 64
        || !mutation
            .rt_op_id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || mutation.action.is_empty()
        || mutation.action.len() > 64
    {
        return Err(invalid());
    }
    let current = match fence::check_fence(db, &scope, accepted)? {
        Err(refusal) => return Ok(Err(refusal)),
        Ok(current) => current,
    };
    let historical = super::authority::historical(db, home, &mutation)?;
    if accepted < historical.fence {
        return Ok(Err(MutationRefusal::StaleFence {
            current_fence: current.max(historical.fence),
        }));
    }
    historical.require_reconciled()?;
    let parents = mutation.scope.parent_barriers(db)?;
    let stored = identity(db, &mutation.rt_op_id)?;
    let new = stored.is_none();
    let origin = fence::encode(mutation.originating_fence);
    let (binding, boot_id) = mutation.lifetime.binding(generation)?;
    let rank = if let Some(stored) = stored {
        if stored.scope != scope
            || stored.action != mutation.action
            || stored.origin != origin
            || stored.fingerprint != mutation.fingerprint
            || stored.descendants != mutation.descendants.value()
        {
            return Err(RuntimeError::rejected(
                "runtime_mutation_replay_mismatch",
                "mutation replay differs from its original admission",
            ));
        }
        if stored.parents != parents {
            return Err(fence::parent_superseded());
        }
        if stored.generation != binding || stored.boot_id.as_deref() != boot_id {
            if accepted <= current
                || !fence::allow_receiver_reexecution(
                    &mutation,
                    (&stored.generation, stored.boot_id.as_deref()),
                    (&binding, boot_id),
                )
            {
                return Err(generation_changed());
            }
            db.execute(
                "UPDATE mutation_receipts SET generation=?,boot_id=?,state=0,terminal_rank=NULL,
                 outcome=NULL WHERE scope=? AND operation=?",
                params![binding.as_slice(), boot_id, scope, mutation.rt_op_id],
            )
            .map_err(|_| storage_error())?;
        }
        fence::verify_workspace_closure(db, &mutation, &scope, stored.rank)?;
        stored.rank
    } else {
        let watermark: Option<Vec<u8>> = db
            .query_row(
                "SELECT origin FROM mutation_origins WHERE scope=? AND action=?",
                params![scope, mutation.action],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| storage_error())?;
        if let Some(watermark) = watermark {
            if mutation.originating_fence <= fence::decode(&watermark)? {
                return Err(RuntimeError::rejected(
                    "runtime_mutation_receipt_evicted",
                    "the original mutation is below the durable replay horizon",
                ));
            }
        }
        crate::ledger_storage::reserve::require(directory)?;
        0
    };
    let barrier = i64::from(new && mutation.descendants == Descendants::Invalidate);
    let admitted = i64::from(new);
    let current_rank = db.query_row(
        "INSERT INTO mutation_scopes(scope,current_fence,admissions,barrier,blocked) VALUES (?,?,?,?,?)
         ON CONFLICT(scope) DO UPDATE SET current_fence=excluded.current_fence,
           admissions=admissions+excluded.admissions, barrier=barrier+excluded.barrier,
           blocked=max(blocked,excluded.blocked) RETURNING admissions",
        params![scope, fence::encode(accepted).as_slice(), admitted, barrier, barrier],
        |row| row.get(0),
    ).map_err(|_| storage_error())?;
    let admission_rank = if new {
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
        current_rank
    } else {
        rank
    };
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

fn identity(db: &Connection, id: &str) -> Result<Option<StoredIdentity>> {
    db.query_row(
        "SELECT scope,action,origin,fingerprint,sandbox_barrier,workspace_barrier,generation,boot_id,admission_rank,descendants
         FROM mutation_receipts WHERE operation=?",
        [id],
        |row| Ok(StoredIdentity {
            scope: row.get(0)?, action: row.get(1)?, origin: row.get(2)?, fingerprint: row.get(3)?,
            parents: [row.get(4)?, row.get(5)?], generation: row.get(6)?, boot_id: row.get(7)?, rank: row.get(8)?, descendants: row.get(9)?,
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
    if outcome
        .as_ref()
        .is_some_and(|outcome| outcome.state() != state)
    {
        return Err(invalid());
    }
    Ok((state, outcome))
}

fn finish(
    db: &Connection,
    permit: &MutationPermit,
    outcome: MutationOutcome,
    bytes: Vec<u8>,
) -> Result<(bool, Option<i64>, usize)> {
    let (state, prior) = read_outcome(db, permit)?;
    if state != 1 {
        return if prior.as_ref() == Some(&outcome) {
            Ok((false, None, 0))
        } else {
            Err(invalid())
        };
    }
    let terminal = matches!(outcome.state(), 2 | 3);
    let rank = if terminal {
        let rank: i64 = db.query_row(
            "UPDATE mutation_scopes SET completions=completions+1 WHERE scope=? RETURNING completions",
            [&permit.scope],
            |row| row.get(0),
        ).map_err(|_| storage_error())?;
        Some(rank)
    } else {
        None
    };
    db.execute(
        "UPDATE mutation_receipts SET state=?,terminal_rank=?,outcome=? WHERE scope=? AND operation=?",
        params![outcome.state(), rank, bytes, permit.scope, permit.mutation.rt_op_id],
    ).map_err(|_| storage_error())?;
    if matches!(outcome, MutationOutcome::Completed { .. })
        && permit.mutation.descendants == Descendants::ActivateOnSuccess
    {
        db.execute(
            "UPDATE mutation_scopes SET blocked=0 WHERE scope=?",
            [&permit.scope],
        )
        .map_err(|_| storage_error())?;
    }
    let evicted = if let Some(rank) = rank {
        db.execute(
            "DELETE FROM mutation_receipts WHERE scope=? AND terminal_rank<=?",
            params![permit.scope, rank - RECEIPTS_PER_SCOPE],
        )
        .map_err(|_| storage_error())?
    } else {
        0
    };
    super::budget::revision(db)?;
    Ok((true, rank, evicted))
}
