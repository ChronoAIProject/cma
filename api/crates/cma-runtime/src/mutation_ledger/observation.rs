use std::time::Instant;

use super::{invalid, storage_error, Ledger};
use crate::failure::Result;
use cma_runtime_wire::runtime_ledger_status::{RuntimeLedgerCounters, RuntimeLedgerStatus};

impl Ledger {
    pub(crate) async fn observation(&self) -> Result<RuntimeLedgerStatus> {
        self.verify()?;
        let generation = super::fence::encode(self.config.generation);
        self.storage
            .call(move |db| {
                let tx = db.unchecked_transaction().map_err(|_| storage_error())?;
                let store: Vec<u8> = tx
                    .query_row(
                        "SELECT store_id FROM metadata WHERE singleton=1",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|_| storage_error())?;
                let store_id = uuid::Uuid::from_slice(&store)
                    .map_err(|_| invalid())?
                    .to_string();
                let (revision, authority, logical_processes) = tx
                    .query_row(
                        "SELECT revision,
                 (SELECT count(*) FROM mutation_scopes)+(SELECT count(*) FROM authority),
                 (SELECT count(*) FROM logical_processes WHERE scope IN (zeroblob(8),?))
                 FROM accounting WHERE singleton=1",
                        [generation.as_slice()],
                        |row| Ok((count(row, 0)?, count(row, 1)?, count(row, 2)?)),
                    )
                    .map_err(|_| storage_error())?;
                let allocated_pages: u64 = tx
                    .pragma_query_value(None, "page_count", |row| count(row, 0))
                    .map_err(|_| storage_error())?;
                let maximum_pages: u64 = tx
                    .pragma_query_value(None, "max_page_count", |row| count(row, 0))
                    .map_err(|_| storage_error())?;

                // Old terminal records are migration evidence. Unresolved old work
                // remains visible until its recovery obligations have been settled.
                let counters = tx
                    .query_row(
                        "WITH counts AS (
                     SELECT scope,count(*) AS operations,
                         sum(state IN (2,3)) AS terminal,sum(state=0) AS admitted,
                         sum(state=1) AS started,sum(state=4) AS indeterminate
                       FROM mutation_receipts GROUP BY scope
                     UNION ALL
                     SELECT scope,count(*),0,sum(status=0),sum(status=1),sum(status=4)
                       FROM operations WHERE status IN (0,1,4) GROUP BY scope
                 )
                 SELECT count(*),coalesce(sum(operations),0),coalesce(sum(terminal),0),
                     coalesce(max(terminal),0),coalesce(sum(admitted),0),
                     coalesce(sum(started),0),coalesce(sum(indeterminate),0)
                 FROM counts",
                        [],
                        |row| {
                            Ok(RuntimeLedgerCounters {
                                store_id,
                                revision,
                                receipt_scopes: count(row, 0)?,
                                operations: count(row, 1)?,
                                terminal: count(row, 2)?,
                                max_terminal_per_scope: count(row, 3)?,
                                admitted: count(row, 4)?,
                                started: count(row, 5)?,
                                indeterminate: count(row, 6)?,
                                authority,
                                logical_processes,
                                allocated_bytes: allocated_pages * 4096,
                                maximum_bytes: maximum_pages * 4096,
                            })
                        },
                    )
                    .map_err(|_| storage_error())?;
                tx.commit().map_err(|_| storage_error())?;
                Ok(RuntimeLedgerStatus::Indexed { counters })
            })
            .await
    }
}

fn count(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(column)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, value))
}

pub(super) fn checkpoint(
    identity: (&str, &super::Mutation, u64, i64),
    phase: &'static str,
    new: bool,
    terminal_rank: Option<i64>,
    evicted: usize,
    started: Instant,
) {
    let (scope, mutation, fence, admission_rank) = identity;
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    use sha2::{Digest, Sha256};
    let scope_digest = format!("{:x}", Sha256::digest(scope));
    tracing::debug!(
        phase,
        scope_digest,
        action = mutation.action,
        operation_digest = mutation.rt_op_id,
        authority_fence = fence,
        originating_fence = mutation.originating_fence,
        admission_rank,
        terminal_rank,
        new,
        evicted,
        elapsed_us = started.elapsed().as_micros() as u64,
        "runtime mutation ledger checkpoint committed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutation_ledger::tests::{add, remove, Fixture};
    #[tokio::test]
    async fn pending_cleanup_counts_as_unresolved_work_without_a_reservation() {
        let fixture = Fixture::new();
        let ledger = fixture.open(true).await;
        ledger.admit(1, vec![add(0)]).await.unwrap();
        let record = ledger.begin(add(0)).await.unwrap().record;
        ledger
            .finish(
                record
                    .failed(
                        &crate::failure::RuntimeError::rejected("synthetic", "synthetic failure"),
                        false,
                    )
                    .unwrap(),
            )
            .await
            .unwrap();
        ledger.admit(2, vec![remove()]).await.unwrap();
        ledger.begin(remove()).await.unwrap();
        let RuntimeLedgerStatus::Indexed { counters } = ledger.observation().await.unwrap() else {
            unreachable!()
        };
        assert_eq!(counters.started, 1);
        assert_eq!(counters.operations, 1);
        assert_eq!(counters.terminal, 0);
        assert_eq!(
            ledger.started_page(0, String::new()).await.unwrap().len(),
            1
        );
        ledger.close().await.unwrap();
    }
}
