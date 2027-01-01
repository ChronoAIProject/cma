//! The terminal retirement and its removal wait for a released archive.
use super::*;
use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
use crate::store::sandbox_transactions::atomic_retire::{publish_in_transaction, Seal};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::{sandbox_mongo::signed, MongoSandboxStore};
use layer2_core::sandbox::{lifecycle::MajorOpKind, store::SandboxStoreError};
use mongodb::bson::doc;

impl MongoSandboxStore {
    pub(crate) async fn publish_retirement(
        &self,
        target: &RetireTarget<'_>,
        now_ms: i64,
        retention: std::time::Duration,
    ) -> std::result::Result<RetirementPublication, SandboxStoreError> {
        let write_store = self.clone();
        let verify_store = self.clone();
        let sandbox_id = target.sandbox_id.clone();
        let owner = target.owner.clone();
        let op_id = target.op_id.to_owned();
        let fence = target.write_fence;
        let (verify_id, verify_owner, verify_op_id) =
            (sandbox_id.clone(), owner.clone(), op_id.clone());
        // The retry and commit reconciliation futures each retain the original
        // identity without borrowing the caller's target.
        self.retirement_transaction(
            async move |tx| {
                let target = RetireTarget {
                    sandbox_id: &sandbox_id,
                    owner: &owner,
                    op_id: &op_id,
                    write_fence: fence,
                };
                publish_in_transaction(&write_store, tx, &target, now_ms, retention).await
            },
            async move |result| {
                let RetirementPublication::Retired { purge_after } = &result else {
                    return Ok(None);
                };
                let row = verify_store
                    .read_retirement_receipt(
                        "terminal retirement commit",
                        doc! {
                            "_id": verify_id.as_str(),
                            "owner": verify_owner.as_str(),
                            "status": "retired",
                            "op_lease.op_id": verify_op_id.as_str(),
                            "op_lease.op_fence": signed(fence, "retirement publication fence")
                                .map_err(SandboxStoreError::Corrupt)?,
                            "purge_after": purge_after,
                        },
                    )
                    .await?;
                let Some(row) = row else { return Ok(None) };
                let (sandbox, lease, _) = Seal::read_snapshot(&row)?;
                if sandbox.id != verify_id
                    || sandbox.owner != verify_owner
                    || sandbox.status != layer2_core::sandbox::SandboxStatus::Retired
                    || sandbox.purge_after.as_deref() != Some(purge_after)
                    || lease.op_id != verify_op_id
                    || lease.op_fence != fence
                {
                    return Err(SandboxStoreError::Corrupt(
                        "retirement publication disagrees with the committed parent".into(),
                    ));
                }
                Ok(Some(result))
            },
        )
        .await
    }
}

/// Purge and verified account erasure call this inside their deletion session.
/// Only authorized account erasure omits the normal retention deadline.
pub(in crate::store) async fn retirement_allows_removal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    retention_now: Option<&str>,
) -> std::result::Result<bool, ApplyError> {
    use crate::store::sandbox_transactions::atomic_retire::{corrupt, guard_error, Parent, Seal};
    use layer2_core::sandbox::lifecycle::SandboxStatus;
    use mongodb::bson::DateTime;

    let current = check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?;
    if current != FenceCheck::Current {
        return Ok(false);
    }
    let Some(parent) = Parent::load(store, tx, target.sandbox_id, target.owner).await? else {
        return Ok(false);
    };
    let Some(lease) = parent
        .lease
        .as_ref()
        .filter(|lease| lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == target.op_id)
    else {
        return Ok(false);
    };
    if parent.status != SandboxStatus::Retired || parent.archive_pending()? {
        return Ok(false);
    }
    let deadline = parent
        .aggregate
        .purge_after
        .as_deref()
        .ok_or_else(|| corrupt("retirement deadline is missing"))?;
    let deadline = DateTime::parse_rfc3339_str(deadline).map_err(corrupt)?;
    if let Some(now) = retention_now {
        let now = DateTime::parse_rfc3339_str(now).map_err(corrupt)?;
        if now < deadline {
            return Ok(false);
        }
    }
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    seal.is_settled(store, tx, target.write_fence).await
}

pub(in crate::store) fn archive_pending(row: &Document) -> Result<bool> {
    original::archive_pending(row, READERS)
}

#[cfg(test)]
#[path = "completion_guard_tests.rs"]
mod tests;
