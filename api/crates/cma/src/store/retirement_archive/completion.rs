//! The terminal retirement and its removal wait for a released archive.
use super::*;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::sandbox_transactions::atomic_retire::{
    load_parent, publish_in_transaction, Seal,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::MongoSandboxStore;
use cma_core_store::retirement_archive::removal::{
    removal_allowed, RemovalPort, RetiredRow, Retirement,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};

impl MongoSandboxStore {
    pub(crate) async fn publish_retirement(
        &self,
        target: &RetireTarget<'_>,
        now_ms: i64,
        retention: std::time::Duration,
    ) -> std::result::Result<RetirementPublication, SandboxStoreError> {
        let fence = target.write_fence;
        let published = (
            self.clone(),
            target.sandbox_id.clone(),
            target.owner.clone(),
            target.op_id.to_owned(),
        );
        let (verify_store, verify_id, verify_owner, verify_op_id) = published.clone();
        // The retry and commit reconciliation futures each retain the original
        // identity without borrowing the caller's target.
        self.core()
            .retirement_transaction(
                &published,
                |tx, (store, sandbox_id, owner, op_id)| {
                    Box::pin(async move {
                        let target = RetireTarget {
                            sandbox_id,
                            owner,
                            op_id,
                            write_fence: fence,
                        };
                        publish_in_transaction(store, tx, &target, now_ms, retention).await
                    })
                },
                async move |result| {
                    let RetirementPublication::Retired { purge_after } = &result else {
                        return Ok(None);
                    };
                    let sent = Retirement {
                        sandbox: &verify_id,
                        owner: &verify_owner,
                        operation: &verify_op_id,
                        fence,
                    };
                    let row = verify_store
                        .read_retirement_receipt(
                            "terminal retirement commit",
                            sent.stored_end(purge_after)?,
                        )
                        .await?;
                    let Some(row) = row else { return Ok(None) };
                    let (sandbox, lease, _) = Seal::read_snapshot(&row)?;
                    sent.confirm(&sandbox, &lease, purge_after)?;
                    Ok(Some(result))
                },
            )
            .await
    }
}

/// Purge and verified account erasure call this inside their deletion session.
/// Both omit the time: the purge has compared the deadline before, and authorized account erasure does not wait for it.
pub(in crate::store) async fn retirement_allows_removal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    retention_now: Option<&str>,
) -> std::result::Result<bool, ApplyError> {
    let retirement = Retirement {
        sandbox: target.sandbox_id,
        owner: target.owner,
        operation: target.op_id,
        fence: target.write_fence,
    };
    removal_allowed(&store.sandboxes, store, &retirement, retention_now, tx).await
}

/// The stored parent and the sealed debts of a retirement.
impl RemovalPort for MongoSandboxStore {
    const READERS: OriginalReaders = READERS;

    async fn retired_row(
        &self,
        retirement: &Retirement<'_>,
        session: &mut ClientSession,
    ) -> std::result::Result<Option<RetiredRow>, ApplyError> {
        let parent = load_parent(self, session, retirement.sandbox, retirement.owner).await?;
        Ok(parent.map(|parent| RetiredRow {
            status: parent.status,
            lease: parent.lease,
            purge_after: parent.aggregate.purge_after,
            row: parent.row,
        }))
    }

    async fn debts_settled(
        &self,
        retirement: &Retirement<'_>,
        (row, lease): (&Document, &ActiveOpLease),
        session: &mut ClientSession,
    ) -> std::result::Result<bool, ApplyError> {
        let seal = Seal::read(row, retirement.sandbox, retirement.owner, lease)?;
        seal.is_settled(self, session, retirement.fence).await
    }
}

pub(in crate::store) fn archive_pending(row: &Document) -> Result<bool> {
    original::archive_pending(row, READERS)
}

#[cfg(test)]
#[path = "completion_guard_tests.rs"]
mod tests;
