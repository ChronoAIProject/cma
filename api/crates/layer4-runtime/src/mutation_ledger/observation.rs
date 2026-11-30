use std::time::Instant;

use super::{invalid, Ledger};
use crate::failure::Result;
use layer3_adapter::{RuntimeLedgerCounters, RuntimeLedgerStatus};

impl Ledger {
    pub(crate) async fn observation(&self) -> Result<RuntimeLedgerStatus> {
        let s = self.snapshot().await?;
        let unsigned = |n| u64::try_from(n).map_err(|_| invalid());
        Ok(RuntimeLedgerStatus::Indexed {
            counters: RuntimeLedgerCounters {
                revision: unsigned(s.revision)?,
                operations: unsigned(s.operations)?,
                terminal: unsigned(s.terminal)?,
                authority: unsigned(s.authority)?,
                reserved_bytes: unsigned(s.reserved_bytes)?,
                normal_outstanding: unsigned(s.pending)?,
                logical_processes: unsigned(s.processes)?,
                allocated_bytes: unsigned(s.allocated_bytes)?,
                maximum_bytes: unsigned(s.maximum_bytes)?,
                normal_outstanding_limit: u64::MAX,
                transaction_headroom_bytes: 0,
                emergency_remaining_bytes: s.emergency_remaining_bytes,
                emergency_limit_bytes: crate::ledger_storage::reserve::BYTES,
            },
        })
    }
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
        assert_eq!(counters.normal_outstanding, 1);
        assert_eq!(counters.operations, 2);
        assert_eq!(counters.terminal, 1);
        assert_eq!(counters.reserved_bytes, 0);
        assert_eq!(
            ledger.started_page(0, String::new()).await.unwrap().len(),
            1
        );
        ledger.close().await.unwrap();
    }
}
