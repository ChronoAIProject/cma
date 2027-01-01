//! Whether the data of a retired Sandbox may be removed, and whether a stored retirement is the one that was sent.

use std::future::Future;

use cma_kit_mongo::{
    guarded::{check_fence, FenceCheck},
    signed,
};
use layer2_core::{
    sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError, Sandbox, SandboxStatus},
    SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Collection,
};

use super::{
    original::{archive_pending, OriginalReaders},
    removal_rules::{retention_over, retirement_confirmed, retirement_done, RetirementEnd},
};
use crate::sandbox_transactions::ApplyError;

/// The retirement that a removal or a read-back belongs to.
#[derive(Clone, Copy)]
pub struct Retirement<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub operation: &'a str,
    pub fence: u64,
}

/// A stored Sandbox, as the application has read and validated it.
pub struct RetiredRow {
    pub status: SandboxStatus,
    pub lease: Option<ActiveOpLease>,
    pub purge_after: Option<String>,
    pub row: Document,
}

/// What the check of a removal takes from the application.
pub trait RemovalPort: Sync {
    const READERS: OriginalReaders;

    /// Read the row of this Sandbox and owner in this transaction.
    fn retired_row(
        &self,
        retirement: &Retirement<'_>,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<RetiredRow>, ApplyError>> + Send;
    /// Whether every debt that the sealed retirement expects is settled under its fence.
    fn debts_settled(
        &self,
        retirement: &Retirement<'_>,
        retired: (&Document, &ActiveOpLease),
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send;
}

/// Ask in the deletion session whether the data of a retired Sandbox may be removed.
/// Without a time, the caller has answered for the deadline: the purge compares it in the same session, and the erasure of an account does not wait.
// formal: core — Ask for the fence, the finished retirement, its archive, its deadline and its debts in this order, and end at the first one that is open. | MongoDB transaction and the application's row reader | A missing or unreadable deadline is corrupt. Also decided by retirement_archive::removal_rules::retention_over. | retirement_archive::removal_rules::retirement_done
pub async fn removal_allowed<P: RemovalPort>(
    parents: &Collection<Document>,
    port: &P,
    retirement: &Retirement<'_>,
    now: Option<&str>,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let id = retirement.sandbox.as_str();
    if check_fence(parents, session, id, retirement.fence).await? != FenceCheck::Current {
        return Ok(false);
    }
    let Some(retired) = port.retired_row(retirement, session).await? else {
        return Ok(false);
    };
    let Some(lease) = &retired.lease else {
        return Ok(false);
    };
    let held = Some((lease.op_kind, lease.op_id.as_str()));
    if !retirement_done(held, retirement.operation, retired.status) {
        return Ok(false);
    }
    if archive_pending(&retired.row, P::READERS).map_err(corrupt)? {
        return Ok(false);
    }
    let deadline = retired.purge_after.as_deref();
    let deadline = millis(deadline.ok_or_else(|| corrupt("retirement deadline is missing"))?)?;
    if !retention_over(now.map(millis).transpose()?, deadline) {
        return Ok(false);
    }
    port.debts_settled(retirement, (&retired.row, lease), session)
        .await
}

impl Retirement<'_> {
    /// The row that this retirement leaves behind.
    // formal: no decision — Name the identity, the lease and the deadline of the row.
    pub fn stored_end(&self, purge_after: &str) -> Result<Document, SandboxStoreError> {
        let fence = signed(self.fence, "retirement publication fence");
        Ok(doc! {
            "_id": self.sandbox.as_str(),
            "owner": self.owner.as_str(),
            "status": "retired",
            "op_lease.op_id": self.operation,
            "op_lease.op_fence": fence.map_err(SandboxStoreError::Corrupt)?,
            "purge_after": purge_after,
        })
    }

    /// Prove that a stored row is the end of this retirement.
    // formal: core — Compare the decoded row with the retirement that was sent. Another row is corrupt. | retirement_archive::removal_rules::retirement_confirmed
    pub fn confirm(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
        purge_after: &str,
    ) -> Result<(), SandboxStoreError> {
        let stored = RetirementEnd {
            sandbox: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            operation: &lease.op_id,
            fence: lease.op_fence,
        };
        let sent = RetirementEnd {
            sandbox: self.sandbox.as_str(),
            owner: self.owner.as_str(),
            operation: self.operation,
            fence: self.fence,
        };
        let deadlines = (sandbox.purge_after.as_deref(), purge_after);
        if retirement_confirmed(sandbox.status, stored, sent, deadlines) {
            Ok(())
        } else {
            Err(SandboxStoreError::Corrupt(
                "retirement publication disagrees with the committed parent".into(),
            ))
        }
    }
}

// formal: no decision — Read a stored time, and name an unreadable one.
fn millis(time: &str) -> Result<i64, ApplyError> {
    DateTime::parse_rfc3339_str(time)
        .map(DateTime::timestamp_millis)
        .map_err(corrupt)
}

// formal: no decision — Keep the text of an unreadable row.
fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}
