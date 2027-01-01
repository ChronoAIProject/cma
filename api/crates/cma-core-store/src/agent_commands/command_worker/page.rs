//! Read one page of the commands that still need work, beside the owners of their Agents.

use cma_operation_runner::agent_ownership::ReconciliationOwner;
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{
    agent_io::{finish_command_work_page, AdmittedAgentCommand, CommandLedgerError},
    store::{Page, PageRequest},
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::Hint,
    Cursor,
};

use super::{
    rules::{observed_lifetime, scan_is_full, scanned_row, JoinedLease, RowRead, ScannedRow},
    CommandWorkerEffects,
};
use crate::{
    agent_commands::{
        reconcile_telemetry::Outcome,
        reconciliation_filter::blocks_discovery,
        reconciliation_park::{stop_response_recheck, MalformedDisposition},
        records::{self, work_scan_status_filter},
        turn_cancel::validate_retained_cancel,
    },
    CoreStore,
};

const SCAN_TIME: std::time::Duration = std::time::Duration::from_secs(10);

/// A page of commands, with the observed owners when the scan could join them.
pub type WorkPage = (Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>);

impl CoreStore {
    /// The owner observation never grants execution, and it cannot hide a row
    /// or change the cursor of the ledger.
    // formal: core — Return the readable commands of one page in the order of their IDs, and record every damaged one. | MongoDB cursor and command ledger | The next page starts after the last examined row, readable or not. Also decided by agent_commands::command_worker::rules::scanned_row. | agent_commands::command_worker::rules::scan_is_full
    pub async fn command_work_page(
        &self,
        effects: &impl CommandWorkerEffects,
        page: &PageRequest,
    ) -> Result<WorkPage, CommandLedgerError> {
        PageRequest::new(page.limit, page.cursor.clone())
            .map_err(|_| CommandLedgerError::Invalid)?;
        let mut filter = doc! {
            "status": work_scan_status_filter(),
            "_id": { "$type": "string" },
            "$expr": { "$not": [blocks_discovery()] },
        };
        if effects.scan_is_empty(filter.clone()).await {
            let (items, next) = (Vec::new(), None);
            return Ok((Page { items, next }, None));
        }
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$type": "string", "$gt": cursor });
        }
        let (mut cursor, joined) = self.scan_commands(effects, filter, page.limit).await?;
        let mut owners = joined.then(Vec::new);
        let mut items = Vec::new();
        let mut examined = 0;
        let mut last = page.cursor.clone();
        let mut next = None;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            if scan_is_full(examined, page.limit) {
                next = last;
                break;
            }
            examined += 1;
            let document = if joined {
                row.get_document("command")
                    .map_err(|_| CommandLedgerError::Corrupt)?
            } else {
                &row
            };
            let id = document
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            last = Some(id.to_owned());
            match read_scanned(document)? {
                Some(command) => {
                    if let Some(owners) = &mut owners {
                        owners.extend(observed_owner(effects, &row, &command));
                    }
                    items.push(command);
                }
                None => self.record_malformed_command(effects, document).await?,
            }
        }
        effects.observe_scan(examined == 0);
        let mut result = finish_command_work_page(items, page)?;
        result.next = next;
        Ok((result, owners))
    }

    /// Only the scanned page is joined with its owners.
    // formal: no decision — Join the owners where Agents are owned, and read the plain rows when there are none or the join fails.
    async fn scan_commands(
        &self,
        effects: &impl CommandWorkerEffects,
        filter: Document,
        limit: u16,
    ) -> Result<(Cursor<Document>, bool), CommandLedgerError> {
        let limit = i64::from(limit) + 1;
        let hint = Hint::Name("agent_command_work_scan".into());
        if effects.agents_are_owned() {
            let owners = cma_operation_runner::owner_observation::COMMAND_SCAN_OWNER_LOOKUP
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Bson::from(value)))
                .collect::<Document>();
            let joined = self
                .command_rows()
                .aggregate([
                    doc! {"$match": filter.clone()},
                    doc! {"$sort": {"_id": 1}},
                    doc! {"$limit": limit},
                    // Malformed-row disposition compares the exact stored BSON.
                    doc! {"$project": {"_id": 0, "command": "$$ROOT", "scan_time": "$$NOW"}},
                    doc! {"$lookup": owners},
                ])
                .hint(hint.clone())
                .max_time(SCAN_TIME)
                .await;
            if let Ok(cursor) = joined {
                return Ok((cursor, true));
            }
        }
        self.command_rows()
            .find(filter)
            .sort(doc! { "_id": 1 })
            .hint(hint)
            .limit(limit)
            .max_time(SCAN_TIME)
            .await
            .map(|cursor| (cursor, false))
            .map_err(|_| CommandLedgerError::Unavailable)
    }

    // formal: no decision — Record a damaged row, then count and log what was recorded.
    async fn record_malformed_command(
        &self,
        effects: &impl CommandWorkerEffects,
        row: &Document,
    ) -> Result<(), CommandLedgerError> {
        match self
            .record_malformed_reconciliation(row, effects.build_source())
            .await?
        {
            MalformedDisposition::UnsupportedSchema => Outcome::UnsupportedEnvelope.record(),
            MalformedDisposition::Unchanged => {}
            MalformedDisposition::Recorded(block) => {
                Outcome::Blocked(block).record();
                block.log(row.get_str("_id").unwrap_or_default(), None);
            }
        }
        Ok(())
    }
}

/// The command of a scanned row, or nothing when the row is damaged.
// formal: core — Return a readable command whose reported loss still has its valid Stop receipt. | BSON and Layer 2 target contract | The receipt is checked only for a command that waits for the check of its lost target. | agent_commands::command_worker::rules::scanned_row
#[doc(hidden)]
pub fn read_scanned(row: &Document) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    let command = records::read(row);
    let read = match &command {
        Ok(_) => RowRead::Command,
        Err(CommandLedgerError::Corrupt) => RowRead::Damaged,
        Err(_) => RowRead::Refused,
    };
    let receipt = command.as_ref().ok().and_then(|command| {
        stop_response_recheck(row).map(|_| validate_retained_cancel(row, command).is_ok())
    });
    match scanned_row(read, receipt) {
        ScannedRow::Return => command.map(Some),
        ScannedRow::Record => Ok(None),
        ScannedRow::Refuse => command.and(Err(CommandLedgerError::Unavailable)),
    }
}

// formal: core — Report the one owner that still holds a lease of this Agent at the time of the scan. | BSON and ownership record | Exactly one joined row names an owner. | agent_commands::command_worker::rules::observed_lifetime
fn observed_owner(
    effects: &impl CommandWorkerEffects,
    row: &Document,
    command: &AdmittedAgentCommand,
) -> Option<ReconciliationOwner> {
    let owners = row.get_array("scan_owner").ok()?;
    let lease = owners
        .first()
        .and_then(Bson::as_document)
        .and_then(|owner| effects.read_owner_lease(owner));
    let joined = lease.as_ref().map(|lease| JoinedLease {
        agent: lease.token.agent_id.as_str(),
        expires_at: lease.expires_at_ms,
    });
    let now = row.get_datetime("scan_time").ok()?.timestamp_millis();
    let agent = command.receipt.envelope.agent_id.as_str();
    let remaining_ms = observed_lifetime(owners.len(), joined, agent, now)?;
    Some(ReconciliationOwner {
        token: lease?.token,
        remaining_ms,
    })
}
