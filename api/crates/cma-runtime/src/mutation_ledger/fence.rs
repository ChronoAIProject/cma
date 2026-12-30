use crate::failure::Result;
use cma_runtime::admission::{
    admission_fence_present, admission_fence_refusal, mutation_scope_id, workspace_admission,
};
use cma_runtime::decisions::{begin_ledger_entry, stale_fence, LedgerBegin};
use cma_runtime::enforcement;
use cma_runtime_wire::wire::v4::MutationRefusal;

pub(super) use cma_runtime::enforcement::encode_fence as encode;

// formal: blocked — Convert the checked fence decoding refusal into the ledger RuntimeError. | fence_decoding_contract
pub(super) fn decode(value: &[u8]) -> Result<u64> {
    enforcement::decode_fence(value).ok_or_else(super::invalid)
}

use std::time::Instant;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::ring::{self, MutationEntry, MutationPermit};
use super::{authority, invalid, storage_error, Fenced, Ledger, Mutation};
use crate::failure::RuntimeError;
pub(crate) use cma_runtime::admission::Descendants;

/// Each scope has its own fence sequence. Active credential delivery advances
/// with custody generations rather than major-operation fences, so
/// `Credential` is fenced apart from `Sandbox` while honoring its barrier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum MutationScope {
    Sandbox,
    Workspace { workspace: String },
    AgentSlot { workspace: String, slot: String },
    Credential,
}

impl MutationScope {
    // formal: blocked — Validate scope identifiers with the checked rule before Serde JSON encodes the tagged key. | mutation_scope_id_contract
    pub(super) fn key(&self) -> Result<String> {
        match self {
            Self::Workspace { workspace } if !mutation_scope_id(workspace) => return Err(invalid()),
            Self::AgentSlot { workspace, slot }
                if !mutation_scope_id(workspace) || !mutation_scope_id(slot) =>
            {
                return Err(invalid());
            }
            _ => {}
        }
        serde_json::to_string(self).map_err(|_| invalid())
    }

    // formal: blocked — Project the tagged scope and satisfy the ordered lookup requests from SQLite. | parent_barriers_contract
    pub(super) fn parent_barriers(&self, db: &Connection) -> Result<[i64; 2]> {
        use cma_runtime::admission::{parent_barriers, LedgerScope, ParentRead};

        let scope = match self {
            Self::Sandbox => LedgerScope::Sandbox,
            Self::Workspace { .. } => LedgerScope::Workspace,
            Self::Credential => LedgerScope::Credential,
            Self::AgentSlot { workspace, .. } => LedgerScope::AgentSlot(workspace),
        };
        let read = |parent: Self| {
            db.query_row(
                "SELECT barrier,blocked FROM mutation_scopes WHERE scope=?",
                [parent.key()?],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| storage_error())
        };
        let mut sandbox = None;
        let mut workspace = None;
        loop {
            match parent_barriers(scope, sandbox, workspace) {
                ParentRead::Sandbox => sandbox = Some(read(Self::Sandbox)?),
                ParentRead::Workspace(key) => {
                    workspace = Some(read(Self::Workspace {
                        workspace: key.to_owned(),
                    })?);
                }
                ParentRead::Superseded => return Err(parent_superseded()),
                ParentRead::Ready(root, local) => return Ok([root, local]),
            }
        }
    }
}

pub(super) fn parent_superseded() -> RuntimeError {
    RuntimeError::rejected(
        "runtime_mutation_parent_superseded",
        "the parent resource no longer authorizes this mutation",
    )
}

#[derive(Clone, Debug)]
pub(crate) enum MutationLifetime {
    /// A filesystem effect on the exact retained home.
    Home,
    /// A boot-local effect. Supply the current supervisor's verified boot ID.
    Runtime { boot_id: String },
}

impl MutationLifetime {
    // formal: blocked — Project Home and Runtime binding fields and convert the checked refusal into RuntimeError. | ledger_binding_contract
    pub(super) fn binding(&self, generation: [u8; 8]) -> Result<([u8; 8], Option<&str>)> {
        let boot = match self {
            Self::Home => None,
            Self::Runtime { boot_id } => Some(boot_id.as_str()),
        };
        enforcement::ledger_binding(generation, boot).ok_or_else(invalid)
    }
}

// formal: blocked — Read the scoped fence through rusqlite and convert the checked refusal to the wire error. | fence_refusal_contract
pub(super) fn check_fence(db: &Connection, scope: &str, accepted: u64) -> Fenced<u64> {
    let current = read_fence(db, scope)?;
    if let Some(current_fence) = stale_fence(accepted, current) {
        return Ok(Err(MutationRefusal::StaleFence { current_fence }));
    }
    Ok(Ok(current))
}

// formal: core — Read the optional SQLite row and preserve the checked absence or decode result. | enforcement::read_stored_fence
fn read_fence(db: &Connection, scope: &str) -> Result<u64> {
    let current: Option<Vec<u8>> = db
        .query_row(
            "SELECT current_fence FROM mutation_scopes WHERE scope=?",
            [scope],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| storage_error())?;
    enforcement::read_stored_fence(current.as_deref()).ok_or_else(invalid)
}

#[cfg(test)]
#[test]
fn stored_fence_sqlite_absence_and_malformed_row_are_distinct() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE mutation_scopes(scope TEXT PRIMARY KEY, current_fence BLOB)")
        .unwrap();
    assert_eq!(read_fence(&db, "scope").unwrap(), 0);

    for invalid_bytes in [b"".as_slice(), &[7], &[0; 8], &[1; 9]] {
        db.execute(
            "INSERT OR REPLACE INTO mutation_scopes VALUES (?, ?)",
            params!["scope", invalid_bytes],
        )
        .unwrap();
        assert_eq!(
            read_fence(&db, "scope").unwrap_err().code,
            "mutation_ledger_invalid"
        );
    }

    db.execute(
        "UPDATE mutation_scopes SET current_fence=? WHERE scope=?",
        params![7u64.to_be_bytes().as_slice(), "scope"],
    )
    .unwrap();
    assert_eq!(read_fence(&db, "scope").unwrap(), 7);

    for invalid_type in [
        rusqlite::types::Value::Null,
        rusqlite::types::Value::Integer(7),
    ] {
        db.execute(
            "UPDATE mutation_scopes SET current_fence=? WHERE scope=?",
            params![invalid_type, "scope"],
        )
        .unwrap();
        assert_eq!(
            read_fence(&db, "scope").unwrap_err().code,
            "mutation_ledger_storage_hold"
        );
    }
}

impl Ledger {
    /// Read the applicable fence before consulting an external retirement archive.
    /// Admission rechecks it before accessing a receipt or claiming an effect.
    pub(crate) async fn check_mutation_fence(
        &self,
        authority_fence: u64,
        mutation: &Mutation,
    ) -> Fenced<()> {
        self.verify()?;
        let scope = mutation.scope.key()?;
        let mutation = mutation.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                Ok(check_admission(&tx, &scope, authority_fence, &mutation)?.map(|_| ()))
            })
            .await
    }

    pub(crate) async fn admit_mutation(
        &self,
        authority_fence: u64,
        mutation: Mutation,
    ) -> Fenced<MutationPermit> {
        Ok(self
            .admit_in_tx(authority_fence, mutation, false)
            .await?
            .map(|(permit, _)| permit))
    }

    pub(crate) async fn admit_and_begin_mutation(
        &self,
        authority_fence: u64,
        mutation: Mutation,
    ) -> Fenced<(MutationPermit, MutationEntry)> {
        Ok(self
            .admit_in_tx(authority_fence, mutation, true)
            .await?
            .map(|(permit, entry)| (permit, entry.expect("begin entry"))))
    }

    async fn admit_in_tx(
        &self,
        authority_fence: u64,
        mutation: Mutation,
        begin: bool,
    ) -> Fenced<(MutationPermit, Option<MutationEntry>)> {
        self.verify()?;
        let scope = mutation.scope.key()?;
        let generation = encode(self.config.generation);
        let directory = self.directory.clone();
        let require_reserve = move || crate::ledger_storage::reserve::require(&directory);
        let home = self.config.home.clone();
        self.storage
            .call(move |db| {
                let start = Instant::now();
                let tx = db.transaction().map_err(|_| storage_error())?;
                let (permit, new) = match ring::admit(
                    &tx,
                    require_reserve,
                    &home,
                    generation,
                    scope,
                    authority_fence,
                    mutation,
                )? {
                    Ok(admitted) => admitted,
                    Err(refusal) => return Ok(Err(refusal)),
                };
                let entry = if begin {
                    verify_workspace_admission(
                        &tx,
                        &permit.mutation,
                        &permit.scope,
                        permit.admission_rank,
                    )?;
                    Some(begin_in_tx(&tx, &permit)?)
                } else {
                    None
                };
                super::budget::revision(&tx)?;
                tx.commit().map_err(|_| storage_error())?;
                permit.observe("admit", new, None, 0, start);
                if let Some(entry) = &entry {
                    permit.observe("begin", matches!(entry, MutationEntry::New), None, 0, start);
                }
                Ok(Ok((permit, entry)))
            })
            .await
    }

    pub(crate) async fn begin_mutation(&self, permit: &MutationPermit) -> Fenced<MutationEntry> {
        let start = Instant::now();
        let result = self
            .with_mutation(permit, |db, permit| {
                let entry = begin_in_tx(db, permit)?;
                if matches!(entry, MutationEntry::New) {
                    super::budget::revision(db)?;
                }
                Ok(entry)
            })
            .await?;
        if let Ok(entry) = &result {
            permit.observe("begin", matches!(entry, MutationEntry::New), None, 0, start);
        }
        Ok(result)
    }
}

// formal: blocked — Read and update a rusqlite transaction using the checked ledger entry disposition. | ledger_begin_contract
fn begin_in_tx(db: &Connection, permit: &MutationPermit) -> Result<MutationEntry> {
    let (state, outcome) = ring::read_outcome(db, permit)?;
    match begin_ledger_entry(state, outcome.is_some()) {
        LedgerBegin::Start => {
            db.execute(
                "UPDATE mutation_receipts SET state=1 WHERE scope=? AND operation=?",
                params![permit.scope, permit.mutation.rt_op_id],
            )
            .map_err(|_| storage_error())?;
            Ok(MutationEntry::New)
        }
        LedgerBegin::Resume => Ok(MutationEntry::Started),
        LedgerBegin::Replay => outcome.map(MutationEntry::Settled).ok_or_else(invalid),
        LedgerBegin::Invalid => Err(invalid()),
    }
}

// formal: blocked — Read rusqlite scope and historical witnesses around the checked zero and stale fence gates. | fence_refusal_contract
pub(super) fn check_admission<'a>(
    db: &Connection,
    scope: &str,
    accepted: u64,
    mutation: &'a Mutation,
) -> Fenced<(u64, authority::Historical<'a>)> {
    if !admission_fence_present(accepted) {
        return Err(invalid());
    }
    let current = read_fence(db, scope)?;
    if let Some(current_fence) = admission_fence_refusal(accepted, current, None) {
        return Ok(Err(MutationRefusal::StaleFence { current_fence }));
    }
    let historical = authority::historical(db, mutation)?;
    if let Some(current_fence) = admission_fence_refusal(accepted, current, Some(historical.fence))
    {
        return Ok(Err(MutationRefusal::StaleFence { current_fence }));
    }
    Ok(Ok((current, historical)))
}

/// Opening or closing a Workspace subtree requires its latest admission.
/// A retained earlier operation cannot publish over a newer barrier change.
// formal: blocked — Project the Serde scope and read the durable admission and closure through rusqlite. | workspace_admission_contract
pub(super) fn verify_workspace_admission(
    db: &Connection,
    mutation: &Mutation,
    scope: &str,
    admission_rank: i64,
) -> Result<()> {
    let Some(require_closed) = workspace_admission(
        matches!(mutation.scope, MutationScope::Workspace { .. }),
        mutation.descendants,
    ) else {
        return Ok(());
    };
    let owns_closure = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM mutation_scopes WHERE scope=? AND admissions=?
         AND (?=0 OR (blocked=1 AND barrier>0)))",
            (scope, admission_rank, require_closed),
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| storage_error())?;
    if owns_closure {
        Ok(())
    } else {
        Err(parent_superseded())
    }
}

// formal: blocked — Reserve disk space through the filesystem callback before binding the verified receipt projection to rusqlite. | receiver_update_contract
pub(super) fn rebind_receiver(
    db: &Connection,
    scope: &str,
    operation: &str,
    binding: (&[u8], Option<&str>),
    state: i64,
    require_reserve: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // A Started effect still needs reconciliation. Retained terminal receipts
    // were specific to the earlier receiver and cannot be replayed on this one.
    let update =
        enforcement::receiver_update(scope, operation, binding, state).ok_or_else(|| {
            RuntimeError::rejected(
                "runtime_mutation_outcome_unknown",
                "resolve the earlier receiver's indeterminate effect before reexecution",
            )
        })?;
    let update = enforcement::reserve_receiver(update, require_reserve())?;
    db.execute(
        "UPDATE mutation_receipts SET generation=?,boot_id=?,state=?,terminal_rank=?,outcome=?
         WHERE scope=? AND operation=?",
        params![
            update.generation,
            update.boot_id,
            update.state,
            update.terminal_rank,
            update.outcome,
            update.scope,
            update.operation,
        ],
    )
    .map_err(|_| storage_error())?;
    Ok(())
}
