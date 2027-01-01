//! Publish the end of a sealed retirement in the caller's transaction.

use std::time::Duration;

use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::retirement_seal::rules::{
    retirement_finality_step, retirement_publication_source, RetirementFinality,
    RetirementFinalityStep, RetirementPublicationSource, RetirementPublicationWrite,
};
use super::retirement_seal::{
    read_retirement_parent, read_retirement_pool_claims, retirement_status_fields,
    write_retirement_publication, RetireTarget, RetirementParent, RetirementPublication,
};
use super::{corrupt, ApplyError};
use crate::guarded::check_fence;
use crate::CoreStore;

pub mod rules;
use rules::{pool_claim_step, PoolClaimObserved, PoolClaimStep};

const OUTBOX_DEBTS: &str = "outbox_debts";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// The steps that the owners of the seal, the debts, the archive, the Home and the events keep.
/// `L` is the seal as its owner reads it.
pub struct RetirementPublicationCalls<S, L> {
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub read_seal:
        fn(&RetirementParent, &RetireTarget<'_>, &ActiveOpLease) -> Result<L, ApplyError>,
    /// Whether every debt of the seal is closed under this write fence.
    pub debts_closed: for<'a> fn(&'a S, &'a mut ClientSession, &'a L, u64) -> Step<'a, bool>,
    /// Whether one stored pool claim of this retirement is settled.
    pub pool_claim_settled:
        for<'a> fn(&'a S, &'a mut ClientSession, &'a Document) -> Step<'a, bool>,
    pub archive_pending: fn(&Document) -> Result<bool, ApplyError>,
    /// The fields of a Home that its worker has released.
    pub settled_home_fields: fn(&Document, &SandboxId) -> Result<Document, ApplyError>,
    /// Write a time in milliseconds, moved by this duration, as the store keeps it.
    pub time: fn(i64, Duration) -> Result<String, SandboxStoreError>,
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, ()>,
}

impl CoreStore {
    /// Retire the Sandbox when its debts, its pool claims and its archive are complete.
    /// A wake is only a hint, so every condition is read again in this transaction.
    // formal: blocked — Check the fence and the lease, then every condition in order, and write the end only after the last one. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_seal::rules::retirement_publication_source, sandbox_transactions::retirement_seal::rules::retirement_finality_step and sandbox_transactions::retirement_seal::rules::retirement_publication_write. | retirement_publication::a_sealed_retirement_is_published_after_its_last_check
    pub async fn publish_retirement<S, L>(
        &self,
        store: &S,
        session: &mut ClientSession,
        target: &RetireTarget<'_>,
        (now_ms, retention): (i64, Duration),
        calls: &RetirementPublicationCalls<S, L>,
    ) -> Result<RetirementPublication, ApplyError> {
        let (rows, id) = (self.sandboxes(), target.sandbox_id);
        let parent =
            read_retirement_parent(&rows, session, id, target.owner, calls.read_sandbox).await?;
        let Some(parent) = parent else {
            return Ok(RetirementPublication::Superseded);
        };
        let fence = check_fence(&rows, session, id.as_str(), target.write_fence).await?;
        let lease = parent.lease.as_ref();
        let (lease, retired) =
            match retirement_publication_source(fence, lease, parent.status, target.op_id) {
                RetirementPublicationSource::StaleFence => {
                    return Ok(RetirementPublication::StaleFence);
                }
                RetirementPublicationSource::Superseded => {
                    return Ok(RetirementPublication::Superseded);
                }
                RetirementPublicationSource::Retired(lease) => (lease, true),
                RetirementPublicationSource::Retiring(lease) => (lease, false),
            };
        let seal = (calls.read_seal)(&parent, target, lease)?;
        if retired {
            let purge_after = parent.aggregate.purge_after;
            return Ok(RetirementPublication::Retired {
                purge_after: purge_after
                    .ok_or_else(|| corrupt("retirement deadline is missing"))?,
            });
        }
        let closed = (calls.debts_closed)(store, session, &seal, target.write_fence).await?;
        let mut observation = RetirementFinality::DebtsClosed(closed);
        loop {
            match retirement_finality_step(observation) {
                RetirementFinalityStep::Pending => return Ok(RetirementPublication::Pending),
                RetirementFinalityStep::ReadPoolCleanup => {
                    let pending = self
                        .pool_cleanup_pending(store, session, target, calls)
                        .await?;
                    observation = RetirementFinality::PoolCleanupPending(pending);
                }
                RetirementFinalityStep::ReadArchive => {
                    let pending = (calls.archive_pending)(&parent.row)?;
                    observation = RetirementFinality::ArchivePending(pending);
                }
                RetirementFinalityStep::Publish => break,
            }
        }

        let at = (calls.time)(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
        let purge_after = (calls.time)(now_ms, retention).map_err(ApplyError::Domain)?;
        let mut fields = retirement_status_fields(parent.revision, SandboxStatus::Retired, &at)?;
        fields.extend((calls.settled_home_fields)(&parent.row, id)?);
        fields.extend(retired_fields(&at, &purge_after));
        let mutation = doc! { "$set": fields, "$unset": runtime_fields() };
        let write =
            write_retirement_publication(&rows, session, id, target.write_fence, mutation).await?;
        match write {
            RetirementPublicationWrite::RecordEvent => {}
            RetirementPublicationWrite::StaleFence => {
                return Ok(RetirementPublication::StaleFence);
            }
            RetirementPublicationWrite::Superseded => {
                return Ok(RetirementPublication::Superseded);
            }
        }
        let kind = SandboxEventKind::StatusChanged {
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired,
        };
        (calls.append_event)(store, session, id, at, kind).await?;
        Ok(RetirementPublication::Retired { purge_after })
    }

    /// Whether a pool claim of this Sandbox still waits for its cleanup.
    // formal: blocked — Read the stored claims one by one on the caller's session and check each before the next. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_publication::rules::pool_claim_step. | retirement_publication::a_publication_waits_for_every_condition
    async fn pool_cleanup_pending<S, L>(
        &self,
        store: &S,
        session: &mut ClientSession,
        target: &RetireTarget<'_>,
        calls: &RetirementPublicationCalls<S, L>,
    ) -> Result<bool, ApplyError> {
        let debts = self.database().collection::<Document>(OUTBOX_DEBTS);
        let mut rows =
            read_retirement_pool_claims(&debts, session, target.sandbox_id, target.owner).await?;
        let mut step = PoolClaimStep::ReadNext;
        loop {
            let observed = match step {
                PoolClaimStep::ReadNext => {
                    let next = rows.next(&mut *session).await.transpose();
                    PoolClaimObserved::Next(next.map_err(ApplyError::Driver)?)
                }
                PoolClaimStep::Check(row) => {
                    let settled = (calls.pool_claim_settled)(store, session, &row).await?;
                    PoolClaimObserved::Settled(settled)
                }
                PoolClaimStep::Pending => return Ok(true),
                PoolClaimStep::Closed => return Ok(false),
            };
            step = pool_claim_step(observed);
        }
    }
}

// formal: no decision — List the fields that a retired Sandbox gets, in both stored places.
fn retired_fields(at: &str, purge_after: &str) -> Document {
    doc! {
        "retired_at": at,
        "record.retired_at": at,
        "purge_after": purge_after,
        "record.purge_after": purge_after,
        "runtime_version": Bson::Null,
        "record.credential.delivered": false,
        "record.credential.revoke_debt": Bson::Array(Vec::new()),
    }
}

// formal: no decision — List the fields of the Runtime and its credentials, which a retired Sandbox no longer has.
fn runtime_fields() -> Document {
    doc! {
        "record.runtime": "",
        "record.lifecycle.runtime_provision": "",
        "record.lifecycle.suspended_runtime": "",
        "record.credential.current": "",
        "record.credential.pending": "",
    }
}
