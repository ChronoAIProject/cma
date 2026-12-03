//! Bounded, transactional renewal of captured numbered lifecycle leases.

use super::{
    membership::{lifecycle_coll, lifecycle_renewal_sets, LifecycleRenewalSets},
    renewal_batch::lifecycle_set_filter,
    renewal_retry::{retry_renewal, AttemptError, AttemptOutcome, RenewalAttempt},
    *,
};
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use layer2_core::agent_ownership::STORE_DEADLINE_MS;
use mongodb::options::{ReadConcern, ReadPreference};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

struct LifecycleRenewal<'a> {
    store: &'a MongoAgentOwnership,
    member: &'a str,
    claims: &'a [LifecycleLeaseClaim],
    until: Instant,
}

#[async_trait::async_trait]
impl RenewalAttempt for LifecycleRenewal<'_> {
    type Output = Vec<LifecycleLeaseClaim>;

    async fn attempt(&mut self) -> Result<AttemptOutcome<Self::Output>, OwnershipError> {
        let now_ms = self.store.server_now().await?;
        let work = lifecycle_renewal_sets(self.member, self.claims, now_ms)?;
        if work.is_empty() {
            return Ok(AttemptOutcome::Finished(Vec::new()));
        }
        let permit = self
            .store
            .admit_member_write(self.member, self.until, "renew_lifecycle")
            .await
            .map_err(unavailable)?;
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        let outcome = with_member_permit(
            permit.map(|permit| AdmittedTransaction::new(permit, &session)),
            self.store
                .lifecycle_renewal_attempt(self.member, &work, &mut session),
        )
        .await;
        let uncertain = match outcome {
            Ok(CommitOutcome::Committed) => false,
            Ok(CommitOutcome::Unknown(_)) => true,
            Ok(CommitOutcome::Retry(error)) => return Ok(AttemptOutcome::Retry(error)),
            Err(AttemptError::Driver(error)) if known_aborted(&error) => {
                return Ok(AttemptOutcome::Retry(error));
            }
            Ok(CommitOutcome::Failed(error)) | Err(AttemptError::Driver(error)) => {
                return Err(unavailable(error));
            }
            Err(AttemptError::Domain(error)) => return Err(error),
        };
        // Resolve uncertainty only through the exact majority readback.
        self.store
            .confirm_lifecycle_renewal(work, uncertain)
            .await
            .map(AttemptOutcome::Finished)
    }

    fn observe_retry(&mut self, _: &mongodb::error::Error) {
        tracing::debug!("Lifecycle lease renewal transaction aborted and will retry");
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
        retry_renewal(LifecycleRenewal {
            store: self,
            member,
            claims,
            until,
        })
        .await
    }

    async fn lifecycle_renewal_attempt(
        &self,
        member: &str,
        work: &LifecycleRenewalSets<'_>,
        session: &mut ClientSession,
    ) -> Result<CommitOutcome, AttemptError> {
        let write = match start_transaction(session).await {
            Ok(()) => self.apply_lifecycle_renewal(member, work, session).await,
            Err(error) => Err(AttemptError::Driver(error)),
        };
        if write.is_err() {
            if let Err(error) = session.abort_guarded().await {
                tracing::warn!(error_kind = ?error.kind, "Lifecycle renewal abort was not acknowledged");
            }
        }
        write?;
        Ok(commit_transaction(session).await)
    }

    async fn confirm_lifecycle_renewal(
        &self,
        work: LifecycleRenewalSets<'_>,
        uncertain: bool,
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        let mut confirmed = Vec::new();
        for (resource, candidates) in work {
            let collection = self
                .database
                .collection::<Document>(lifecycle_coll(resource));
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
        if uncertain && confirmed.is_empty() {
            return Err(unavailable(
                "lifecycle lease renewal outcome remains unknown",
            ));
        }
        Ok(confirmed)
    }

    async fn apply_lifecycle_renewal(
        &self,
        member: &str,
        work: &LifecycleRenewalSets<'_>,
        session: &mut ClientSession,
    ) -> Result<(), AttemptError> {
        self.open_with_read(member, session).await?;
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
            return Err(AttemptError::Domain(OwnershipError::Stale));
        }
        for (resource, rows) in work {
            let filter = lifecycle_set_filter(*resource, rows.iter().map(|(before, _)| *before))
                .map_err(AttemptError::Domain)?;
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
            tracing::debug!(
                collection = lifecycle_coll(*resource),
                captured = rows.len(),
                matched = result.matched_count,
                "Lifecycle lease renewal batch attempted"
            );
        }
        Ok(())
    }
}
