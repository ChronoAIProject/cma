use super::{renewal_diagnostics::RenewalDiagnostic, *};
use crate::store::member_write_diagnostics::MemberWrite;
use cma_operation_runner::agent_ownership::{
    batch_commit::{self, BatchCommitUnconfirmed},
    challenge_renewal::{ChallengeStore, Receipt},
};
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use layer2_core::agent_ownership::{RenewalBatch, STORE_DEADLINE_MS};
use mongodb::{
    bson::Bson,
    options::{ReadConcern, ReadPreference},
};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;

pub(super) use cma_operation_runner::agent_ownership::batch_commit::{finalize_batch_renewal, BatchCommit};

// formal: blocked — Carry the driver's acknowledgment and original error into the shared async settle path, which applies settle_batch_commit on a majority readback. | batch_confirmed_metric_counts_one_on_direct_commit_and_after_retry
pub(super) async fn resolve_batch_commit<F, Fut>(
    outcome: CommitOutcome,
    diagnostic: &mut RenewalDiagnostic<'_>,
    confirm_unknown: F,
) -> Result<BatchCommit, OwnershipError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<bool, OwnershipError>>,
{
    let acknowledgment = match outcome {
        CommitOutcome::Committed => Ok(BatchCommit::Committed),
        CommitOutcome::Retry(error) => Ok(BatchCommit::Retry(error)),
        CommitOutcome::Unknown(error) => Err(BatchCommitUnconfirmed::Unknown(error)),
        CommitOutcome::Failed(error) => Err(BatchCommitUnconfirmed::Failed(error)),
    };
    batch_commit::resolve_batch_commit(acknowledgment, diagnostic, confirm_unknown).await
}

impl ChallengeStore for MongoAgentOwnership {
    // formal: no decision — Wait for the member's permit under the challenge's renewal class.
    async fn admit_renewal(
        &self,
        instance: &str,
        until: Instant,
    ) -> Result<Option<admission::MemberPermit>, tokio::time::error::Elapsed> {
        self.admit_member_write(instance, until, "renew").await
    }

    // formal: no decision — Renew one exact owner within the challenge's cutoff.
    async fn renew_alone(&self, token: &OwnershipToken, until: Instant) -> Receipt {
        self.renew_owner_until(token, Some(until)).await
    }

    // formal: no decision — Form the exact set, then settle its one bounded write.
    async fn renew_together(
        &self,
        tokens: &[OwnershipToken],
        until: Instant,
        permit: Option<admission::MemberPermit>,
    ) -> Result<Result<RenewalBatch, OwnershipError>, OwnershipError> {
        let set = RenewalSet::new(tokens)?;
        let mut diagnostic = RenewalDiagnostic::for_batch(tokens);
        let result = tokio::time::timeout_at(
            until,
            self.renew_batch_with_retry(&set, &mut diagnostic, until, permit),
        )
        .await;
        Ok(finalize_batch_renewal(result, &mut diagnostic))
    }
}

struct RenewalSet<'a> {
    instance: &'a str,
    tokens: &'a [OwnershipToken],
    owners: Document,
}

impl<'a> RenewalSet<'a> {
    fn new(tokens: &'a [OwnershipToken]) -> Result<Self, OwnershipError> {
        let first = tokens
            .first()
            .ok_or_else(|| invalid("empty renewal batch"))?;
        if first.instance_id.is_empty() {
            return Err(invalid("invalid renewal member"));
        }
        let mut ids = BTreeSet::new();
        let mut predicates = Vec::with_capacity(tokens.len());
        for token in tokens {
            if token.instance_id != first.instance_id || !ids.insert(&token.agent_id) {
                return Err(invalid(
                    "batch renewal requires distinct Agents for one member",
                ));
            }
            if token.protocol != PROTOCOL_VERSION {
                return Err(OwnershipError::IncompatibleProtocol);
            }
            if token.epoch == 0 {
                return Err(OwnershipError::Stale);
            }
            let epoch = i64::try_from(token.epoch).map_err(invalid)?;
            predicates.push(doc! {"_id": token.agent_id.as_str(), "epoch": epoch});
        }
        let owners = doc! {
            "instance_id": &first.instance_id,
            "protocol": i64::from(first.protocol),
            "$or": predicates,
            "$expr": {"$and": [
                {"$eq": [{"$type": "$instance_id"}, "string"]},
                {"$eq": [{"$type": "$protocol"}, "long"]},
                {"$eq": [{"$type": "$epoch"}, "long"]},
                {"$eq": [{"$type": "$expires_at"}, "date"]},
                {"$gt": ["$expires_at", "$$NOW"]},
            ]},
        };
        // Reserve space for the driver session and update envelope.
        if owners.to_vec().map_err(invalid)?.len() > 15 * 1024 * 1024 {
            return Err(invalid(
                "ownership renewal predicate exceeds the BSON budget",
            ));
        }
        Ok(Self {
            instance: &first.instance_id,
            tokens,
            owners,
        })
    }

    fn row_limit(&self) -> u32 {
        u32::try_from(self.tokens.len()).expect("renewal set is bounded by BSON size")
    }
}

pub(super) fn owner_filter(tokens: &[OwnershipToken]) -> Result<Document, OwnershipError> {
    Ok(RenewalSet::new(tokens)?.owners)
}

enum Attempt {
    Updated(Vec<OwnershipLease>),
    PartialMatch,
}

enum AttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
}

enum AttemptOutcome {
    Finished(RenewalBatch),
    Retry(mongodb::error::Error),
}

impl From<mongodb::error::Error> for AttemptError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl MongoAgentOwnership {
    pub(super) async fn renew_owner_batch(
        &self,
        tokens: &[OwnershipToken],
        until: Option<Instant>,
    ) -> Result<RenewalBatch, OwnershipError> {
        let set = RenewalSet::new(tokens)?;
        let mut diagnostic = RenewalDiagnostic::for_batch(set.tokens);
        let started = Instant::now();
        // Admission must order a shortened batch by its real cutoff, including
        // a retry after a confirmed partial abort.
        let limit = started + Duration::from_millis(STORE_DEADLINE_MS);
        let deadline = until.map_or(limit, |until| until.min(limit));
        // A queued batch has not written anything. Leave the coordinator
        // one quarter of its original window to check the existing grants.
        // An admitted transaction still owns its entire commit deadline.
        let admission_until = if until.is_some() {
            deadline - deadline.saturating_duration_since(started) / 4
        } else {
            deadline
        };
        if self.uses_member_admission(set.instance) {
            diagnostic.observe_admission(started, deadline);
        }
        let result = tokio::time::timeout_at(
            deadline,
            self.renew_batch_with_retry(&set, &mut diagnostic, admission_until, None),
        )
        .await;
        finalize_batch_renewal(result, &mut diagnostic)
    }

    async fn renew_batch_with_retry(
        &self,
        set: &RenewalSet<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        admission_until: Instant,
        mut admitted: Option<admission::MemberPermit>,
    ) -> Result<RenewalBatch, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        loop {
            diagnostic.phase("member_admission");
            let permit = match admitted.take() {
                Some(permit) => Some(permit),
                None => self
                    .admit_member_write(set.instance, admission_until, "renew_batch")
                    .await
                    .map_err(unavailable)?,
            };
            diagnostic.phase("start_session");
            let session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| diagnostic.driver_error(error))
                .map_err(unavailable)?;
            let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
            let aborted = match with_member_permit(
                permit.map(|permit| AdmittedTransaction::new(permit, &session)),
                self.batch_transaction(set, diagnostic, &mut session),
            )
            .await?
            {
                AttemptOutcome::Finished(result) => return Ok(result),
                AttemptOutcome::Retry(error) => error,
            };
            let conflict = is_write_conflict(&aborted);
            metrics::counter!("cma_agent_ownership_batch_retry_total", "write_conflict" => conflict.to_string()).increment(1);
            tracing::debug!(
                write_conflict = conflict,
                "Agent ownership renewal batch aborted and will retry"
            );
            diagnostic.phase("retry_backoff");
            let backoff = Instant::now();
            tokio::time::sleep(delay).await;
            diagnostic.backoff_completed(backoff.elapsed());
            delay = (delay * 2).min(Duration::from_millis(50));
        }
    }

    async fn batch_transaction(
        &self,
        set: &RenewalSet<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        diagnostic.start_attempt();
        diagnostic.phase("start_transaction");
        let attempt = match start_transaction(session).await {
            Ok(()) => self.renew_batch_attempt(set, diagnostic, session).await,
            Err(error) => Err(AttemptError::Driver(error)),
        };
        match attempt {
            Ok(Attempt::PartialMatch) => {
                confirm_partial_abort(session, diagnostic).await?;
                Ok(AttemptOutcome::Finished(RenewalBatch::PartialMatchAborted))
            }
            Ok(Attempt::Updated(leases)) => {
                diagnostic.phase("commit");
                let outcome = commit_transaction(session).await;
                let decision = resolve_batch_commit(outcome, diagnostic, || {
                    self.confirm_batch_after_unknown(set, &leases)
                })
                .await?;
                Ok(match decision {
                    BatchCommit::Committed => {
                        AttemptOutcome::Finished(RenewalBatch::Committed(leases))
                    }
                    BatchCommit::Retry(error) => AttemptOutcome::Retry(error),
                })
            }
            Err(AttemptError::Domain(error)) => {
                close_transaction(session).await;
                Err(error)
            }
            Err(AttemptError::Driver(error)) => {
                diagnostic.driver_error(&error);
                close_transaction(session).await;
                if known_aborted(&error) {
                    Ok(AttemptOutcome::Retry(error))
                } else {
                    Err(unavailable(error))
                }
            }
        }
    }

    pub(super) async fn observe_batch(
        &self,
        tokens: &[OwnershipToken],
    ) -> Result<Vec<OwnershipLease>, OwnershipError> {
        let set = RenewalSet::new(tokens)?;
        let rows = self
            .batch_read(&set)
            .await
            .map_err(unavailable)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(unavailable)?;
        rows.iter().map(owner_from).collect()
    }

    fn batch_read(&self, set: &RenewalSet<'_>) -> mongodb::action::Find<'_, Document> {
        let count = set.row_limit();
        self.owners
            .find(set.owners.clone())
            .limit(i64::from(count))
            .batch_size(count)
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
    }

    async fn confirm_batch_after_unknown(
        &self,
        set: &RenewalSet<'_>,
        proposed: &[OwnershipLease],
    ) -> Result<bool, OwnershipError> {
        // A commit reply can precede the majority commit point. The unique
        // member read orders the causal readback after the primary's applied
        // writes without issuing another renewal or writing a receipt.
        let mut proof = self
            .client
            .start_session()
            .causal_consistency(true)
            .await
            .map_err(unavailable)?;
        let member = self
            .members
            .find_one(doc! {"_id": set.instance})
            .projection(doc! {"_id": 1})
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(ReadPreference::Primary.into())
            .max_time(Duration::from_millis(750))
            .session(&mut proof)
            .await
            .map_err(unavailable)?;
        if member.is_none() || proof.operation_time().is_none() {
            return Ok(false);
        }
        let mut cursor = self
            .batch_read(set)
            .session(&mut proof)
            .await
            .map_err(unavailable)?;
        let rows = cursor
            .stream(&mut proof)
            .try_collect::<Vec<_>>()
            .await
            .map_err(unavailable)?;
        let observed = rows.iter().map(owner_from).collect::<Result<Vec<_>, _>>()?;
        let by_id: BTreeMap<_, _> = observed
            .iter()
            .map(|lease| (&lease.token.agent_id, lease))
            .collect();
        if observed.len() != proposed.len()
            || proposed
                .iter()
                .any(|lease| by_id.get(&lease.token.agent_id) != Some(&lease))
        {
            return Ok(false);
        }
        Ok(self
            .members
            .find_one(live_member(set.instance, set.tokens.len()))
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .session(&mut proof)
            .await
            .map_err(unavailable)?
            .is_some())
    }

    async fn renew_batch_attempt(
        &self,
        set: &RenewalSet<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<Attempt, AttemptError> {
        // Open the transaction with a read so cancellation cannot strand a
        // first-command write. Validate every owner before locking the member.
        diagnostic.phase("read_owners");
        let mut cursor = self
            .owners
            .find(set.owners.clone())
            .projection(doc! {"_id": 0, "owner": "$$ROOT", "server_now": "$$NOW"})
            .limit(i64::from(set.row_limit()))
            .batch_size(set.row_limit())
            .session(&mut *session)
            .await?;
        let mut owners = BTreeMap::new();
        let mut expiry = None;
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let owner = row
                .get_document("owner")
                .map_err(|e| AttemptError::Domain(invalid(e)))?;
            let lease = owner_from(owner).map_err(AttemptError::Domain)?;
            if owners
                .insert(lease.token.agent_id.clone(), lease.token)
                .is_some()
            {
                return Err(AttemptError::Domain(invalid(
                    "duplicate batch renewal result",
                )));
            }
            if expiry.is_none() {
                let now = row
                    .get_datetime("server_now")
                    .map_err(|e| AttemptError::Domain(invalid(e)))?;
                expiry = Some(
                    now.timestamp_millis()
                        .checked_add(DEFAULT_LEASE_MS as i64)
                        .ok_or_else(|| {
                            AttemptError::Domain(invalid("batch renewal time overflow"))
                        })?,
                );
            }
        }
        drop(cursor);
        diagnostic.phase("fence_member");
        let trace = MemberWrite::start("renew_batch", set.instance, None, None, Some(session.id()));
        let member = trace
            .observe(
                self.members
                    .update_one(
                        live_member(set.instance, set.tokens.len()),
                        doc! {"$inc": {"renewal_revision": 1_i64}},
                    )
                    .session(&mut *session),
            )
            .await?;
        if member.matched_count != 1 {
            return Err(AttemptError::Domain(OwnershipError::Stale));
        }
        let Some(expires_at_ms) = expiry else {
            return Ok(Attempt::PartialMatch);
        };
        if owners.len() != set.tokens.len()
            || set
                .tokens
                .iter()
                .any(|token| owners.get(&token.agent_id) != Some(token))
        {
            return Ok(Attempt::PartialMatch);
        }
        // Use the same server-derived expiry for the write and its receipt.
        // The write predicate rechecks liveness against the later command time.
        diagnostic.phase("renew_owners");
        let updated = self
            .owners
            .update_many(
                set.owners.clone(),
                doc! {"$set": {"expires_at": mongodb::bson::DateTime::from_millis(expires_at_ms)}},
            )
            .session(&mut *session)
            .await?;
        if updated.matched_count != set.tokens.len() as u64 {
            return Ok(Attempt::PartialMatch);
        }
        Ok(Attempt::Updated(
            set.tokens
                .iter()
                .cloned()
                .map(|token| OwnershipLease {
                    token,
                    expires_at_ms,
                })
                .collect(),
        ))
    }
}

fn live_member(instance: &str, count: usize) -> Document {
    let count = i64::try_from(count).expect("renewal set is bounded by BSON size");
    doc! {
        "_id": instance,
        "$expr": {"$and": [
            {"$eq": ["$draining", false]},
            {"$eq": [{"$type": "$protocol"}, "long"]},
            {"$eq": ["$protocol", i64::from(PROTOCOL_VERSION)]},
            {"$eq": [{"$type": "$expires_at"}, "date"]},
            {"$gt": ["$expires_at", "$$NOW"]},
            {"$eq": [{"$type": "$max_owned_agents"}, "long"]},
            {"$gte": ["$max_owned_agents", count]},
        ]},
    }
}

async fn confirm_partial_abort(
    session: &mut ClientSession,
    diagnostic: &mut RenewalDiagnostic<'_>,
) -> Result<(), OwnershipError> {
    // Driver abort hides command failures. Fallback must follow a reply from
    // the same session and transaction, before its driver state is closed.
    diagnostic.phase("abort_partial_match");
    let reply = session
        .client()
        .database("admin")
        .run_command(doc! {"abortTransaction": 1_i32})
        .session(&mut *session)
        .await
        .inspect_err(|error| diagnostic.driver_error(error));
    close_transaction(session).await;
    let reply = reply.map_err(unavailable)?;
    let succeeded = matches!(reply.get("ok"), Some(Bson::Int32(1) | Bson::Int64(1)))
        || matches!(reply.get("ok"), Some(Bson::Double(value)) if *value == 1.0);
    if succeeded && !reply.contains_key("writeConcernError") && !reply.contains_key("errorLabels") {
        Ok(())
    } else {
        Err(unavailable("partial renewal abort was not acknowledged"))
    }
}

async fn close_transaction(session: &mut ClientSession) {
    if session.abort_guarded().await.is_err() {
        tracing::debug!("Agent ownership batch abort could not close the session");
    }
}

fn is_write_conflict(error: &mongodb::error::Error) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure};
    match error.kind.as_ref() {
        ErrorKind::Command(error) => error.code == 112,
        ErrorKind::Write(WriteFailure::WriteError(error)) => error.code == 112,
        _ => false,
    }
}

pub(super) fn lifecycle_set_filter<'a>(
    resource: LifecycleResource,
    claims: impl Iterator<Item = &'a LifecycleLeaseClaim>,
) -> Result<Document, OwnershipError> {
    let mut predicates = Vec::new();
    for claim in claims {
        let lease = &claim.lease;
        let encoded = mongodb::bson::serialize_to_document(lease).map_err(invalid)?;
        predicates.push(doc! {
            "_id": &claim.resource_id,
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": mongodb::bson::serialize_to_bson(&lease.op_kind).map_err(invalid)?,
            "op_lease.op_fence": i64::try_from(lease.op_fence).map_err(invalid)?,
            "op_lease.admitted_fence": encoded.get("admitted_fence").unwrap_or(&Bson::Null).clone(),
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.lease_until_ms": lease.lease_until_ms,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase).map_err(invalid)?,
            "status": &claim.status,
        });
    }
    let terminal = match resource {
        LifecycleResource::Outbox => vec![
            layer2_core::OutboxStatus::Settled.as_str(),
            layer2_core::OutboxStatus::DeadLetter.as_str(),
        ],
        _ => layer2_core::sandbox::lifecycle::TERMINAL_STATUS_NAMES.to_vec(),
    };
    let filter = doc! {
        "$and": [
            {"$or": predicates},
            {"status": {"$nin": terminal}},
        ],
        "$expr": {"$and": [
            {"$eq": [{"$type": "$status"}, "string"]},
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
            {"$eq": [{"$type": "$op_lease.op_kind"}, "string"]},
            {"$eq": [{"$type": "$op_lease.owner_member"}, "string"]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.admitted_fence"}, ["missing", "null", "int", "long"]]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$or": [
                {"$eq": ["$op_lease.phase", "fencing_rollback"]},
                {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        ]},
    };
    if filter.to_vec().map_err(invalid)?.len() > 12 * 1024 * 1024 {
        return Err(invalid(
            "lifecycle lease renewal exceeds the command size budget",
        ));
    }
    Ok(filter)
}
