//! Bounded, transactional renewal of captured numbered lifecycle leases.

use super::{
    renewal_batch::lifecycle_set_filter,
    settlement::{commit_end, settle_failure},
    *,
};
use crate::agent_ownership::{
    acquisition_ops::owner_write_matched,
    membership_lifecycle::{
        lifecycle_collection, lifecycle_renewal_sets, lifecycle_resource_live, LifecycleRenewalSets,
    },
    store_renewal_rules::{
        lifecycle_answer, next_retry_delay_ms, readback_proves_nothing, CommitProof,
        LifecycleAnswer,
    },
};
use mongodb::options::{ReadConcern, ReadPreference};
use tokio::time::timeout_at;

enum RenewalAttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
}

impl From<mongodb::error::Error> for RenewalAttemptError {
    // formal: no decision — Keep the driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: blocked — Bound renew_lifecycle_transaction by one Tokio timer. | store_forwards::an_unreachable_database_is_never_an_answer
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
        .unwrap_or_else(|_| Err(unavailable("lifecycle lease renewal timed out")))
    }

    // formal: core — Return a full renewal, read an unclear one back and repeat only a known abort. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    async fn renew_lifecycle_transaction(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
        until: Instant,
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let mut delay_ms = 5;
        loop {
            let permit = self
                .admit_member_write(member, until, "renew_lifecycle")
                .await
                .map_err(unavailable)?;
            let session = self.client.start_session().await.map_err(unavailable)?;
            let mut session = S::from(session);
            let outcome = S::run(
                Some(S::hold(permit.into_iter().collect(), &session)),
                self.lifecycle_renewal_attempt(member, claims, &mut session),
                |_| true,
            )
            .await;
            match outcome {
                // Every predicate names a distinct resource and the exact live
                // incumbent. A full match plus majority commit proves every write.
                Ok((LifecycleAnswer::AllRenewed, work)) => {
                    return Ok(work
                        .into_values()
                        .flatten()
                        .map(|(_, after)| after)
                        .collect())
                }
                // An uncertain commit can only be resolved by the existing exact
                // majority readback, never another write attempt.
                Ok((LifecycleAnswer::ReadBack(proof), work)) => {
                    return self.confirm_lifecycle_renewal(work, proof).await
                }
                Ok((LifecycleAnswer::Unavailable(error), _)) => return Err(unavailable(error)),
                Err(RenewalAttemptError::Domain(error)) => return Err(error),
                // A known abort permits replay of the complete transaction.
                // Release its permit and sample the server clock again on retry.
                Ok((LifecycleAnswer::Repeat(_), _)) => {}
                Err(RenewalAttemptError::Driver(error)) => {
                    settle_failure(error).map_err(unavailable)?;
                }
            }
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            delay_ms = next_retry_delay_ms(delay_ms, 50);
        }
    }

    // formal: core — Settle one attempt from its commit reply, the matched rows and the leases still live. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::store_renewal_rules::lifecycle_answer
    async fn lifecycle_renewal_attempt<'a>(
        &self,
        member: &str,
        claims: &'a [LifecycleLeaseClaim],
        session: &mut ClientSession,
    ) -> Result<
        (
            LifecycleAnswer<mongodb::error::Error>,
            LifecycleRenewalSets<'a>,
        ),
        RenewalAttemptError,
    > {
        let sampled = Instant::now();
        let write = match S::start_with_read(session).await {
            Ok(()) => self.apply_lifecycle_renewal(member, claims, session).await,
            Err(error) => Err(RenewalAttemptError::Driver(error)),
        };
        match write {
            Ok((work, matched, now_ms)) => {
                let commit = S::commit(session).await;
                // Acknowledgement can arrive after a live fence has expired.
                // Fall back to the exact readback if the deadline is in doubt.
                let at = now_ms
                    .saturating_add(sampled.elapsed().as_millis() as i64)
                    .saturating_add(1);
                let (mut captured, mut live) = (0, 0);
                for (_, row) in work.values().flatten() {
                    captured += 1;
                    live += usize::from(lifecycle_resource_live(&row.lease, at));
                }
                let answer = lifecycle_answer(commit_end(commit), matched, live, captured);
                Ok((answer, work))
            }
            Err(error) => {
                if let Err(error) = S::abort(session).await {
                    tracing::warn!(error_kind = ?error.kind, "Lifecycle renewal abort was not acknowledged");
                }
                Err(error)
            }
        }
    }

    // formal: core — Return the exact renewed rows, or refuse if an unknown commit shows none. | MongoDB driver | A majority read returns only settled rows. | agent_ownership::store_renewal_rules::readback_proves_nothing
    async fn confirm_lifecycle_renewal(
        &self,
        work: LifecycleRenewalSets<'_>,
        proof: CommitProof,
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let mut confirmed = Vec::new();
        for (resource, candidates) in work {
            let collection = self
                .database
                .collection::<Document>(lifecycle_collection(resource, S::TABLES));
            let predicate =
                lifecycle_set_filter(resource, candidates.iter().map(|(_, after)| after))?;
            let rows = collection
                .find(predicate)
                .projection(doc! {"_id": 1})
                .read_concern(ReadConcern::majority())
                .selection_criteria(ReadPreference::Primary.into())
                .await
                .map_err(unavailable)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(unavailable)?;
            let ids: std::collections::BTreeSet<_> = rows
                .iter()
                .map(|row| row.get_str("_id").map_err(invalid))
                .collect::<Result<_, _>>()?;
            confirmed.extend(candidates.into_iter().filter_map(|(_, after)| {
                ids.contains(after.resource_id.as_str()).then_some(after)
            }));
        }
        if readback_proves_nothing(proof, confirmed.len()) {
            return Err(unavailable(
                "lifecycle lease renewal outcome remains unknown",
            ));
        }
        Ok(confirmed)
    }

    // formal: core — Fence the live member once, then renew every captured lease by its exact predicate. | MongoDB driver | The filter repeats the check in the store. | agent_ownership::acquisition_ops::owner_write_matched
    async fn apply_lifecycle_renewal<'a>(
        &self,
        member: &str,
        claims: &'a [LifecycleLeaseClaim],
        session: &mut ClientSession,
    ) -> Result<(LifecycleRenewalSets<'a>, u64, i64), RenewalAttemptError> {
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
            return Ok((work, 0, now_ms));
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
        if !owner_write_matched(current.matched_count) {
            return Err(RenewalAttemptError::Domain(OwnershipError::Stale));
        }
        let mut matched = 0;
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
                .collection::<Document>(lifecycle_collection(*resource, S::TABLES))
                .update_many(filter, change)
                .session(&mut *session)
                .await?;
            matched += result.matched_count;
            tracing::debug!(
                collection = lifecycle_collection(*resource, S::TABLES),
                captured = rows.len(),
                matched = result.matched_count,
                "Lifecycle lease renewal batch attempted"
            );
        }
        Ok((work, matched, now_ms))
    }
}
