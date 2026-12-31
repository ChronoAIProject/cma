//! Read-only point/range queries: terminal history is never recovery work.
#[cfg(test)]
use std::sync::Arc;

use cma_runtime::permit_evidence::{
    prepared_epoch, prepared_fence, process_filter, process_generation, trash_history,
};
use rusqlite::{params, Connection};
use serde::Serialize;

#[cfg(test)]
use super::{authority, journal};
use super::{invalid, storage_error, Ledger};
use crate::failure::Result;
#[cfg(test)]
use crate::mutation_authority as v1;
#[cfg(test)]
use crate::mutation_journal::{process_history, Operation, Record, Status, Subject};

#[cfg(test)]
pub(super) const STARTED_PAGE: &str = "SELECT identity,record FROM operations INDEXED BY outstanding WHERE scope=? AND status IN (0,1) AND status=1 AND operation_id>? ORDER BY operation_id LIMIT 64";

pub(crate) enum ProcessFilter {
    #[cfg(test)]
    Any,
    Agent(String),
    Worktree(String),
    Workspace(String),
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) revision: i64,
    pub(crate) operations: i64,
    pub(crate) terminal: i64,
    pub(crate) authority: i64,
    pub(crate) reserved_bytes: i64,
    pub(crate) pending: i64,
    pub(crate) processes: i64,
    pub(crate) allocated_bytes: i64,
    pub(crate) maximum_bytes: i64,
    pub(crate) emergency_remaining_bytes: u64,
}

impl Ledger {
    /// Read the exact Home mutation and its publication evidence on the live ledger connection.
    // formal: core — Read additional terminal history only for a checked workspace removal. | permit_evidence::trash_history
    pub(crate) async fn trash_receipt_evidence(
        &self,
        operation: String,
    ) -> Result<Option<crate::workspace_journal::IndexedTrashEvidence>> {
        use crate::failure::RuntimeError;
        use crate::workspace_journal::IndexedTrashEvidence;
        use rusqlite::OptionalExtension;

        let guard = self.guard.clone().ok_or_else(invalid)?;
        guard.verify()?;
        let evidence = self
            .storage
            .call(move |db| {
                guard.verify()?;
                // A read failure leaves trash isolated without releasing the ledger's reserve.
                let read_error = |_| {
                    RuntimeError::unavailable(
                        "mutation_ledger_trash_read_unavailable",
                        "could not read terminal trash evidence",
                    )
                };
                let tx = db.transaction().map_err(read_error)?;
                let evidence = tx
                    .query_row(
                        "SELECT scope, action, outcome, fingerprint FROM mutation_receipts
                         WHERE operation = ? AND generation = zeroblob(8) AND state IN (2, 3)",
                        [operation],
                        |row| {
                            Ok(IndexedTrashEvidence {
                                scope: row.get(0)?,
                                action: row.get(1)?,
                                outcome: row.get(2)?,
                                fingerprint: row.get(3)?,
                                workspace_publications: Vec::new(),
                            })
                        },
                    )
                    .optional()
                    .map_err(read_error)?;
                let evidence = if let Some(mut evidence) = evidence {
                    if trash_history(&evidence.action) {
                        let mut statement = tx
                            .prepare(
                                "SELECT action, outcome FROM mutation_receipts
                                 WHERE scope IN (?1, '{\"kind\":\"sandbox\"}')
                                   AND terminal_rank IS NOT NULL AND state = 2
                                   AND ((scope = ?1 AND action = 'initialize_workspace'
                                         AND generation = zeroblob(8))
                                     OR (scope = '{\"kind\":\"sandbox\"}' AND action = 'bootstrap'))
                                 ORDER BY terminal_rank DESC LIMIT 512",
                            )
                            .map_err(read_error)?;
                        let publications = statement
                            .query_map([&evidence.scope], |row| Ok((row.get(0)?, row.get(1)?)))
                            .map_err(read_error)?;
                        evidence.workspace_publications = publications
                            .collect::<rusqlite::Result<_>>()
                            .map_err(read_error)?;
                    }
                    Some(evidence)
                } else {
                    None
                };
                tx.commit().map_err(read_error)?;
                guard.verify()?;
                Ok(evidence)
            })
            .await?;
        self.verify()?;
        Ok(evidence)
    }

    #[cfg(test)]
    pub(crate) async fn admitted(&self, operation: Operation) -> Result<bool> {
        Ok(self.read_status(operation).await?.is_some())
    }

    #[cfg(test)]
    pub(crate) async fn completed(&self, operation: Operation) -> Result<bool> {
        Ok(self.read_status(operation).await? == Some(Status::Completed))
    }

    #[cfg(test)]
    async fn read_status(&self, operation: Operation) -> Result<Option<Status>> {
        self.verify()?;
        crate::mutation_journal::validate_operation(&self.config, &operation)?;
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                let record =
                    journal::load(db, &config, &operation)?.and_then(|stored| stored.record);
                if record.is_some() {
                    let scope = journal::scope(&config, &operation);
                    process_history::validate(&operation, |id| {
                        journal::load_id(db, &config, &scope, id)
                    })?;
                }
                Ok(record.map(|record| record.status()))
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn recovery_fence(&self, operation: Operation) -> Result<Option<u64>> {
        self.verify()?;
        crate::mutation_journal::validate_operation(&self.config, &operation)?;
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                if let Subject::InstallAgentSkill { request } = &operation.subject {
                    let parent = v1::ResourceKey::AgentHome {
                        agent_id: request.agent_id.as_str().into(),
                    };
                    if v1::require_skill_parent(
                        &authority::load(db, &config, &parent, &[0; 8])?,
                        &operation,
                    )
                    .is_err()
                    {
                        return Ok(None);
                    }
                }
                let records = authority::load(
                    db,
                    &config,
                    &v1::resource_operation(&operation).0,
                    &journal::scope(&config, &operation),
                )?;
                Ok(v1::current(records.iter())
                    .filter(|r| r.operation() == operation)
                    .map(|r| r.authority_fence))
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn started_page(&self, generation: u64, after: String) -> Result<Vec<Record>> {
        self.verify()?;
        if (generation != 0
            && (self.config.home_identity.is_none() || generation != self.config.generation))
            || after.len() > 256
        {
            return Err(invalid());
        }
        let config = Arc::clone(&self.config);
        self.storage
            .call(move |db| {
                let mut statement = db.prepare(STARTED_PAGE).map_err(|_| storage_error())?;
                let mut rows = statement
                    .query(params![generation.to_be_bytes().as_slice(), after])
                    .map_err(|_| storage_error())?;
                let mut records = Vec::new();
                let mut bytes = 0;
                while let Some(row) = rows.next().map_err(|_| storage_error())? {
                    let identity: Vec<u8> = row.get(0).map_err(|_| invalid())?;
                    let payload: Vec<u8> = row.get(1).map_err(|_| invalid())?;
                    if identity.len() > 65536 || payload.len() > 1024 * 1024 {
                        return Err(invalid());
                    }
                    bytes += identity.len() + payload.len();
                    if bytes > 1024 * 1024 {
                        if records.is_empty() {
                            return Err(invalid());
                        }
                        break;
                    }
                    let operation: Operation =
                        serde_json::from_slice(&identity).map_err(|_| invalid())?;
                    if journal::scope(&config, &operation) != generation.to_be_bytes() {
                        return Err(invalid());
                    }
                    let record = Record::decode(&payload, &config)?;
                    record.exact(&operation)?;
                    if record.status() != crate::mutation_journal::Status::Started {
                        return Err(invalid());
                    }
                    let scope = generation.to_be_bytes();
                    process_history::validate(&operation, |id| {
                        journal::load_id(db, &config, &scope, id)
                    })?;
                    records.push(record);
                }
                Ok(records)
            })
            .await
    }

    pub(crate) async fn active(&self, filter: ProcessFilter) -> Result<bool> {
        self.verify()?;
        let scope = process_generation(self.config.home_identity.is_some(), self.config.generation)
            .to_be_bytes();
        self.storage.call(move |db| {
            let result=match filter {
                #[cfg(test)]
                ProcessFilter::Any=>db.query_row("SELECT EXISTS(SELECT 1 FROM logical_processes WHERE scope=?)",[scope.as_slice()],|r|r.get(0)),
                ProcessFilter::Agent(agent)=>db.query_row("SELECT EXISTS(SELECT 1 FROM logical_processes WHERE scope=? AND agent=?)",params![scope.as_slice(),bounded(agent)?],|r|r.get(0)),
                ProcessFilter::Worktree(cwd)=>db.query_row("SELECT EXISTS(SELECT 1 FROM logical_processes WHERE scope=? AND cwd=?)",params![scope.as_slice(),bounded(cwd)?],|r|r.get(0)),
                ProcessFilter::Workspace(root)=>{
                    let root=bounded(root)?;
                    // '/' is the path separator; '0' is its exclusive lexical successor.
                    let start=format!("{root}/");
                    let end=format!("{root}0");
                    db.query_row("SELECT EXISTS(SELECT 1 FROM logical_processes WHERE scope=? AND (cwd=? OR (cwd>=? AND cwd<?)))",params![scope.as_slice(),root,start,end],|r|r.get(0))
                }
            };
            result.map_err(|_|storage_error())
        }).await
    }

    /// Read-only lease authority check for one unowned prepared Agent slot.
    /// Rejects stale fences, blocked/superseded ancestor scopes, or missing/replaced
    /// accepted `open_agent_complete` receipts without mutating the ledger.
    // formal: core — Read all three scoped fences in order and check terminal identity after the read transaction, preserving a separate missing-row refusal. | permit_evidence::prepared_epoch
    pub(crate) async fn verify_prepared_slot_authority(
        &self,
        workspace: String,
        slot: String,
        open_rt_op_id: String,
        boot_id: String,
        authority_fence: u64,
    ) -> Result<()> {
        use super::fence::{check_fence, MutationScope};
        use crate::failure::RuntimeError;
        use rusqlite::OptionalExtension;

        if !prepared_fence(authority_fence) {
            return Err(RuntimeError::rejected(
                "prepared_agent_stale_fence",
                "preparation lease fence is invalid",
            ));
        }
        self.verify()?;
        let sandbox_key = MutationScope::Sandbox.key()?;
        let workspace_key = MutationScope::Workspace {
            workspace: workspace.clone(),
        }
        .key()?;
        let slot_scope = MutationScope::AgentSlot { workspace, slot };
        let slot_key = slot_scope.key()?;
        let generation = self.config.generation.to_be_bytes();
        self.storage
            .call(move |db| {
                let tx = db.unchecked_transaction().map_err(|_| storage_error())?;
                for scope in [&sandbox_key, &workspace_key, &slot_key] {
                    if check_fence(&tx, scope, authority_fence)?.is_err() {
                        return Err(RuntimeError::rejected(
                            "prepared_agent_stale_fence",
                            "preparation lease fence is stale",
                        ));
                    }
                }
                let [sandbox_barrier, workspace_barrier] = slot_scope.parent_barriers(&tx)?;
                type ReceiptRow = (i64, i64, Vec<u8>, Option<String>, i64);
                let receipt: Option<ReceiptRow> = tx
                    .query_row(
                        "SELECT sandbox_barrier, workspace_barrier, generation, boot_id, state
                         FROM mutation_receipts
                         WHERE scope = ?1 AND operation = ?2 AND action = 'open_agent_complete'",
                        params![&slot_key, &open_rt_op_id],
                        |row| {
                            Ok((
                                row.get(0)?,
                                row.get(1)?,
                                row.get(2)?,
                                row.get(3)?,
                                row.get(4)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(|_| storage_error())?;
                let latest: Option<String> = tx
                    .query_row(
                        "SELECT operation FROM mutation_receipts
                         WHERE scope = ?1 AND terminal_rank IS NOT NULL
                         ORDER BY terminal_rank DESC LIMIT 1",
                        [&slot_key],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|_| storage_error())?;
                tx.commit().map_err(|_| storage_error())?;
                let Some((rec_sandbox, rec_workspace, rec_gen, rec_boot, rec_state)) = receipt
                else {
                    return Err(RuntimeError::rejected(
                        "prepared_agent_unavailable",
                        "prepared open receipt is absent for this slot",
                    ));
                };
                if !prepared_epoch(
                    rec_state,
                    rec_boot.as_deref(),
                    &boot_id,
                    [rec_sandbox, rec_workspace],
                    [sandbox_barrier, workspace_barrier],
                    &rec_gen,
                    &generation,
                    latest.as_deref(),
                    &open_rt_op_id,
                ) {
                    return Err(RuntimeError::rejected(
                        "prepared_agent_unavailable",
                        "prepared open receipt does not match this live slot",
                    ));
                }
                Ok(())
            })
            .await?;
        self.verify()?;
        Ok(())
    }

    pub(crate) async fn snapshot(&self) -> Result<Snapshot> {
        self.verify()?;
        let generation = self.config.generation.to_be_bytes();
        let directory = self.directory.clone();
        self.storage.call(move |db| {
            let tx=db.unchecked_transaction().map_err(|_|storage_error())?;
            let mut snapshot=tx.query_row("SELECT revision,operations,terminal,authority,reserved FROM accounting WHERE singleton=1",[],|r|Ok(Snapshot {
                revision:r.get(0)?,operations:r.get(1)?,terminal:r.get(2)?,authority:r.get(3)?,reserved_bytes:r.get(4)?,pending:0,processes:0,allocated_bytes:0,maximum_bytes:0,emergency_remaining_bytes:0,
            })).map_err(|_|storage_error())?;
            (snapshot.pending,snapshot.processes)=tx.query_row("SELECT coalesce(sum(pending),0),coalesce(sum(processes),0) FROM scope_budget WHERE scope IN (zeroblob(8),?)",[generation.as_slice()],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|storage_error())?;
            snapshot.emergency_remaining_bytes=crate::ledger_storage::reserve::remaining(&directory)?;
            snapshot.allocated_bytes=pragma(&tx,"page_count")?*4096;
            snapshot.maximum_bytes=pragma(&tx,"max_page_count")?*4096;
            tx.commit().map_err(|_|storage_error())?;
            Ok(snapshot)
        }).await
    }
}

// formal: core — Use the UTF-8 byte length and preserve the exact query text. | permit_evidence::process_filter
fn bounded(text: String) -> Result<String> {
    if !process_filter(text.len()) {
        Err(invalid())
    } else {
        Ok(text)
    }
}
fn pragma(db: &Connection, name: &str) -> Result<i64> {
    db.pragma_query_value(None, name, |r| r.get(0))
        .map_err(|_| storage_error())
}
