//! The steps that the end of a retirement takes from the owners of its debts, archive, Home and events.

use cma_core_store::sandbox_transactions::retirement_publication::RetirementPublicationCalls;

use super::*;

const CALLS: RetirementPublicationCalls<MongoSandboxStore, Seal> = RetirementPublicationCalls {
    read_sandbox: crate::store::sandboxes::read_sandbox,
    read_seal: |parent, target, lease| {
        Seal::read(&parent.row, target.sandbox_id, target.owner, lease)
    },
    debts_closed: |store, tx, seal, write_fence| Box::pin(seal.is_settled(store, tx, write_fence)),
    pool_claim_settled: |store, tx, row| {
        Box::pin(async move {
            let settled = store.outbox_debts().reference_settled(tx, row, None).await;
            settled.map_err(debt_writer_error)
        })
    },
    archive_pending: |row| crate::store::retirement_archive::archive_pending(row).map_err(corrupt),
    settled_home_fields,
    time: retirement_time,
    append_event: |store, tx, sandbox_id, at, kind| {
        Box::pin(async move {
            append_in_transaction(store, tx, sandbox_id, at, kind).await?;
            Ok(())
        })
    },
};

/// W46. An outbox wake is a hint to recheck MongoDB. Only the worker's durable
/// exact home release settlement qualifies as physical finality.
pub(in crate::store) async fn publish_in_transaction(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, ApplyError> {
    store
        .core()
        .publish_retirement(store, tx, target, (now_ms, retention), &CALLS)
        .await
}
