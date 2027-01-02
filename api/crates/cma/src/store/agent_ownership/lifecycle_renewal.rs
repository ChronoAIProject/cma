//! Bounded, transactional renewal of captured numbered lifecycle leases.

use super::{
    membership::{lifecycle_coll, lifecycle_renewal_sets, LifecycleRenewalSets},
    renewal_batch::lifecycle_set_filter,
    *,
};
use crate::store::sandbox_mongo::start_read_first_transaction;
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedSession, GuardedTerminal as _,
};
use cma_core_store::operation_rules::lifecycle_renewal_rules::{renewal_readback, RenewalCommit};
use cma_kit_mongo::guarded::start_unknown_commit_causal_session;
use layer2_core::agent_ownership::STORE_DEADLINE_MS;
use mongodb::options::{ReadConcern, ReadPreference};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

enum RenewalAttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
}

impl From<mongodb::error::Error> for RenewalAttemptError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl MongoAgentOwnership {
    pub(super) async fn renew_observed_lifecycle_leases(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        timeout_at(
            until,
            self.renew_lifecycle_transaction(member, claims, until),
        )
        .await
        .map_err(|_| unavailable("lifecycle lease renewal timed out"))?
    }

    async fn renew_lifecycle_transaction(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
        until: Instant,
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        loop {
            let permit = self
                .admit_member_write(member, until, "renew_lifecycle")
                .await
                .map_err(unavailable)?;
            let session = self.client.start_session().await.map_err(unavailable)?;
            let mut session = GuardedSession::from(session);
            let outcome = with_member_permit(
                Some(AdmittedTransaction::with_permit(permit, &session)),
                self.lifecycle_renewal_attempt(member, claims, &mut session),
            )
            .await;
            let (work, mode, readback) = match outcome {
                // Every predicate names a distinct resource and the exact live
                // incumbent. A full match plus majority commit proves every write.
                Ok((CommitOutcome::Committed, work, true)) => {
                    return Ok(work
                        .into_values()
                        .flatten()
                        .map(|(_, after)| after)
                        .collect())
                }
                Ok((CommitOutcome::Committed, work, false)) => {
                    (work, RenewalCommit::AcknowledgedPartial, None)
                }
                Ok((CommitOutcome::Unknown(_), work, _)) => {
                    let readback =
                        start_unknown_commit_causal_session(&self.client, session.operation_time())
                            .await
                            .map_err(unavailable)?
                            .ok_or_else(unconfirmed_renewal)?;
                    (work, RenewalCommit::Unknown, Some(readback))
                }
                Ok((CommitOutcome::Retry(error), _, _))
                | Err(RenewalAttemptError::Driver(error))
                    if known_aborted(&error) =>
                {
                    // A known abort permits replay of the complete transaction.
                    // Release its permit and sample the server clock again on retry.
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_millis(50));
                    continue;
                }
                Ok((CommitOutcome::Retry(error) | CommitOutcome::Failed(error), _, _))
                | Err(RenewalAttemptError::Driver(error)) => return Err(unavailable(error)),
                Err(RenewalAttemptError::Domain(error)) => return Err(error),
            };
            // An uncertain commit can only be resolved by the existing exact
            // majority readback, never another write attempt.
            return self.confirm_lifecycle_renewal(work, mode, readback).await;
        }
    }

    async fn lifecycle_renewal_attempt<'a>(
        &self,
        member: &str,
        claims: &'a [LifecycleLeaseClaim],
        session: &mut ClientSession,
    ) -> Result<(CommitOutcome, LifecycleRenewalSets<'a>, bool), RenewalAttemptError> {
        let sampled = Instant::now();
        let write = match start_read_first_transaction(session).await {
            Ok(()) => self.apply_lifecycle_renewal(member, claims, session).await,
            Err(error) => Err(RenewalAttemptError::Driver(error)),
        };
        match write {
            Ok((work, matched, now_ms)) => {
                let outcome = commit_transaction(session).await;
                // Acknowledgement can arrive after a live fence has expired.
                // Fall back to the exact readback if the deadline is in doubt.
                let at = now_ms
                    .saturating_add(sampled.elapsed().as_millis() as i64)
                    .saturating_add(1);
                let live = matched
                    && work.values().flatten().all(|(_, row)| {
                        row.lease.lease_until_ms > at
                            && (row.lease.phase
                                == layer2_core::sandbox::lifecycle::OpExecPhase::FencingRollback
                                || row.lease.deadline_at_ms > at)
                    });
                Ok((outcome, work, live))
            }
            Err(error) => {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(error_kind = ?error.kind, "Lifecycle renewal abort was not acknowledged");
                }
                Err(error)
            }
        }
    }

    // formal: no decision — Read the exact postimages and pass the original observed list to cma_core_store::operation_rules::lifecycle_renewal_rules::renewal_readback.
    async fn confirm_lifecycle_renewal(
        &self,
        work: LifecycleRenewalSets<'_>,
        mode: RenewalCommit,
        mut readback: Option<ClientSession>,
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let mut confirmed = Vec::new();
        for (resource, candidates) in work {
            let collection = self
                .database
                .collection::<Document>(lifecycle_coll(resource));
            let predicate =
                lifecycle_set_filter(resource, candidates.iter().map(|(_, after)| after))?;
            let find = collection
                .find(predicate)
                .projection(doc! {"_id": 1})
                .read_concern(ReadConcern::majority())
                .selection_criteria(ReadPreference::Primary.into());
            let rows = match &mut readback {
                Some(session) => {
                    let mut cursor = find.session(&mut *session).await.map_err(unavailable)?;
                    cursor.stream(session).try_collect::<Vec<_>>().await
                }
                None => {
                    find.await
                        .map_err(unavailable)?
                        .try_collect::<Vec<_>>()
                        .await
                }
            }
            .map_err(unavailable)?;
            let ids: std::collections::BTreeSet<_> = rows
                .iter()
                .map(|row| row.get_str("_id").map_err(invalid))
                .collect::<Result<_, _>>()?;
            confirmed.extend(candidates.into_iter().filter_map(|(_, after)| {
                ids.contains(after.resource_id.as_str()).then_some(after)
            }));
        }
        renewal_readback(mode, &confirmed, unconfirmed_renewal())?;
        Ok(confirmed)
    }

    async fn apply_lifecycle_renewal<'a>(
        &self,
        member: &str,
        claims: &'a [LifecycleLeaseClaim],
        session: &mut ClientSession,
    ) -> Result<(LifecycleRenewalSets<'a>, bool, i64), RenewalAttemptError> {
        // Sample the server clock after admission, in the first read that
        // establishes the transaction snapshot before any member-row write.
        let now_ms = self
            .members
            .find_one(doc! {"_id": member})
            .projection(doc! {"_id": 0, "now": "$$NOW"})
            .session(&mut *session)
            .await?
            .ok_or(RenewalAttemptError::Domain(OwnershipError::Stale))?
            .get_datetime("now")
            .map_err(|e| RenewalAttemptError::Domain(invalid(e)))?
            .timestamp_millis();
        let work =
            lifecycle_renewal_sets(member, claims, now_ms).map_err(RenewalAttemptError::Domain)?;
        if work.is_empty() {
            return Ok((work, true, now_ms));
        }
        let current = self
            .members
            .update_one(
                doc! { "_id": member, "protocol": i64::from(PROTOCOL_VERSION), "draining": false,
                "$expr": {"$gt": ["$expires_at", "$$NOW"]}},
                doc! { "$inc": {"renewal_revision": 1_i64}},
            )
            .session(&mut *session)
            .await?;
        if current.matched_count != 1 {
            return Err(RenewalAttemptError::Domain(OwnershipError::Stale));
        }
        let mut matched = true;
        for (resource, rows) in &work {
            let filter = lifecycle_set_filter(*resource, rows.iter().map(|(before, _)| *before))
                .map_err(RenewalAttemptError::Domain)?;
            let updates = rows
                .iter()
                .map(|(before, after)| {
                    doc! {
                        "case": {"$eq": ["$_id", {"$literal": &before.resource_id}]},
                        "then": after.lease.lease_until_ms,
                    }
                })
                .collect::<Vec<_>>();
            let change = vec![doc! {"$set": {"op_lease.lease_until_ms": {
                "$switch": { "branches": updates, "default": "$op_lease.lease_until_ms" },
            }}}];
            let result = self
                .database
                .collection::<Document>(lifecycle_coll(*resource))
                .update_many(filter, change)
                .session(&mut *session)
                .await?;
            matched &= result.matched_count == rows.len() as u64;
            tracing::debug!(
                collection = lifecycle_coll(*resource),
                captured = rows.len(),
                matched = result.matched_count,
                "Lifecycle lease renewal batch attempted"
            );
        }
        Ok((work, matched, now_ms))
    }
}

// formal: no decision — Construct the original error for an unconfirmed lifecycle renewal.
fn unconfirmed_renewal() -> OwnershipError {
    unavailable("lifecycle lease renewal outcome remains unknown")
}
