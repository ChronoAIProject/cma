use super::{renewal_diagnostics::RenewalDiagnostic, settlement::settle_failure, *};
use crate::agent_ownership::{
    acquisition_ops::{
        classify_acquisition_cas, owner_write_matched, statement_observation, AcquisitionCasOutcome,
    },
    batch_commit::{self, finalize_batch_renewal, BatchCommit, BatchCommitUnconfirmed},
    challenge_renewal::{ChallengeStore, Receipt},
    member_turns::member_is_named,
    store_renewal_rules::{
        batch_is_complete, command_fits, lease_end_ms, next_retry_delay_ms,
        readback_confirms_batch, readback_is_ordered, renewal_window, terminal_statuses,
        token_joins_batch, TerminalStatuses,
    },
};
use cma_kit_mongo::transactions::acknowledged_abort_reply;
use mongodb::{
    bson::Bson,
    options::{ReadConcern, ReadPreference},
};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

// formal: blocked — Carry the driver's acknowledgment and original error into the shared async settle path, which applies settle_batch_commit on a majority readback. | batch_commit::each_driver_result_keeps_its_error_and_only_an_unknown_one_is_read_back
pub async fn resolve_batch_commit<F, Fut>(
    outcome: CommitResolution<mongodb::error::Error>,
    diagnostic: &mut RenewalDiagnostic<'_>,
    confirm_unknown: F,
) -> Result<BatchCommit, OwnershipError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<bool, OwnershipError>>,
{
    let acknowledgment = match outcome {
        CommitResolution::Committed => Ok(BatchCommit::Committed),
        CommitResolution::Retry(error) => Ok(BatchCommit::Retry(error)),
        CommitResolution::Unknown(error) => Err(BatchCommitUnconfirmed::Unknown(error)),
        CommitResolution::Failed(error) => Err(BatchCommitUnconfirmed::Failed(error)),
    };
    batch_commit::resolve_batch_commit(acknowledgment, diagnostic, confirm_unknown).await
}

impl<S: OwnershipSession> ChallengeStore for MongoAgentOwnership<S> {
    // formal: no decision — Wait for the member's permit under the challenge's renewal class.
    async fn admit_renewal(
        &self,
        instance: &str,
        until: Instant,
    ) -> Result<Option<MemberPermit>, Elapsed> {
        self.admit_member_write(instance, until, "renew").await
    }

    // formal: no decision — Renew one exact owner within the challenge's cutoff.
    async fn renew_alone(&self, token: &OwnershipToken, until: Instant) -> Receipt {
        self.renew_owner_until(token, Some(until)).await
    }

    // formal: core — Form the exact set, then settle its one bounded write. | BSON | The encoder measures the real filter. | agent_ownership::store_renewal_rules::token_joins_batch
    async fn renew_together(
        &self,
        tokens: &[OwnershipToken],
        until: Instant,
        permit: Option<MemberPermit>,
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
    // formal: core — Admit only distinct Agents of one named member that fit into one command. | BSON | The encoder measures the real filter. | agent_ownership::store_renewal_rules::token_joins_batch
    fn new(tokens: &'a [OwnershipToken]) -> Result<Self, OwnershipError> {
        let first = tokens
            .first()
            .ok_or_else(|| invalid("empty renewal batch"))?;
        if !member_is_named(&first.instance_id) {
            return Err(invalid("invalid renewal member"));
        }
        let mut ids = BTreeSet::new();
        let mut predicates = Vec::with_capacity(tokens.len());
        for token in tokens {
            let repeated = !ids.insert(&token.agent_id);
            if !token_joins_batch(&first.instance_id, &token.instance_id, repeated) {
                return Err(invalid(
                    "batch renewal requires distinct Agents for one member",
                ));
            }
            let epoch = records::fence_epoch(token)?;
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
        let bytes = owners.to_vec().map_err(invalid)?.len();
        if !command_fits(bytes, 15 * 1024 * 1024) {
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

    // formal: no decision — Return the number of captured owners.
    fn row_limit(&self) -> u32 {
        u32::try_from(self.tokens.len()).expect("renewal set is bounded by BSON size")
    }
}

// formal: core — Return the filter of an owner set that new admits. | BSON | The encoder measures the real filter. | agent_ownership::store_renewal_rules::token_joins_batch
pub(super) fn owner_filter(tokens: &[OwnershipToken]) -> Result<Document, OwnershipError> {
    RenewalSet::new(tokens).map(|set| set.owners)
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
    // formal: no decision — Keep the driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: core — Split the window between admission and the write. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::store_renewal_rules::renewal_window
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
        let caller = until.map(|until| until.saturating_duration_since(started).as_nanos());
        let window = renewal_window(caller);
        let deadline = started + Duration::from_nanos(window.total_ns);
        // A queued batch has not written anything. Leave the coordinator
        // one quarter of its original window to check the existing grants.
        // An admitted transaction still owns its entire commit deadline.
        let admission_until = started + Duration::from_nanos(window.admission_ns);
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

    // formal: core — Repeat a known abort after a growing wait. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::store_renewal_rules::next_retry_delay_ms
    async fn renew_batch_with_retry(
        &self,
        set: &RenewalSet<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        admission_until: Instant,
        mut admitted: Option<MemberPermit>,
    ) -> Result<RenewalBatch, OwnershipError> {
        let mut delay_ms = 5;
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
            let mut session = S::from(session);
            let aborted = match S::run(
                permit.map(|permit| S::hold(vec![permit], &session)),
                self.batch_transaction(set, diagnostic, &mut session),
                |_| true,
            )
            .await?
            {
                AttemptOutcome::Finished(result) => return Ok(result),
                AttemptOutcome::Retry(error) => error,
            };
            let conflict = classify_acquisition_cas(statement_observation(&aborted))
                == AcquisitionCasOutcome::WriteConflict;
            metrics::counter!("cma_agent_ownership_batch_retry_total", "write_conflict" => conflict.to_string()).increment(1);
            tracing::debug!(
                write_conflict = conflict,
                "Agent ownership renewal batch aborted and will retry"
            );
            diagnostic.phase("retry_backoff");
            let backoff = Instant::now();
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            diagnostic.backoff_completed(backoff.elapsed());
            delay_ms = next_retry_delay_ms(delay_ms, 50);
        }
    }

    // formal: core — Return the leases of a confirmed commit, a confirmed partial abort or an error to repeat. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    async fn batch_transaction(
        &self,
        set: &RenewalSet<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        diagnostic.start_attempt();
        diagnostic.phase("start_transaction");
        let attempt = match S::start(session).await {
            Ok(()) => self.renew_batch_attempt(set, diagnostic, session).await,
            Err(error) => Err(AttemptError::Driver(error)),
        };
        let ended = match attempt {
            Ok(Attempt::Updated(leases)) => {
                diagnostic.phase("commit");
                let outcome = S::commit(session).await;
                let decision = resolve_batch_commit(outcome, diagnostic, || {
                    self.confirm_batch_after_unknown(set, &leases)
                })
                .await?;
                return Ok(match decision {
                    BatchCommit::Committed => {
                        AttemptOutcome::Finished(RenewalBatch::Committed(leases))
                    }
                    BatchCommit::Retry(error) => AttemptOutcome::Retry(error),
                });
            }
            Ok(Attempt::PartialMatch) => {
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
                match reply {
                    Ok(reply) if acknowledged_abort_reply(&reply) => {
                        Ok(AttemptOutcome::Finished(RenewalBatch::PartialMatchAborted))
                    }
                    Ok(_) => Err(AttemptError::Domain(unavailable(
                        "partial renewal abort was not acknowledged",
                    ))),
                    Err(error) => Err(AttemptError::Domain(unavailable(error))),
                }
            }
            Err(AttemptError::Driver(error)) => {
                diagnostic.driver_error(&error);
                Err(AttemptError::Driver(error))
            }
            Err(error) => Err(error),
        };
        if S::abort(session).await.is_err() {
            tracing::debug!("Agent ownership batch abort could not close the session");
        }
        match ended {
            Ok(outcome) => Ok(outcome),
            Err(AttemptError::Domain(error)) => Err(error),
            Err(AttemptError::Driver(error)) => settle_failure(error)
                .map(AttemptOutcome::Retry)
                .map_err(unavailable),
        }
    }

    // formal: core — Return the owners of an admitted set that are still live. | BSON | The encoder measures the real filter. | agent_ownership::store_renewal_rules::token_joins_batch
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
        rows.iter()
            .map(|row| records::owner_from(row, S::require_version))
            .collect()
    }

    // formal: no decision — Build the majority read of the captured owners.
    fn batch_read(&self, set: &RenewalSet<'_>) -> mongodb::action::Find<'_, Document> {
        let count = set.row_limit();
        self.owners
            .find(set.owners.clone())
            .limit(i64::from(count))
            .batch_size(count)
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
    }

    // formal: core — Read the exact leases back behind the member row and require all of them. | MongoDB driver | The causal session orders the reads after the commit. | agent_ownership::store_renewal_rules::readback_confirms_batch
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
        let operation_time = proof.operation_time().map(|at| at.time);
        if !readback_is_ordered(member.map_or(0, |_| 1), operation_time) {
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
        let observed = rows
            .iter()
            .map(|row| records::owner_from(row, S::require_version))
            .collect::<Result<Vec<_>, _>>()?;
        let by_id: BTreeMap<_, _> = observed
            .iter()
            .map(|lease| (&lease.token.agent_id, lease))
            .collect();
        let returned: Vec<_> = proposed
            .iter()
            .map(|lease| {
                by_id
                    .get(&lease.token.agent_id)
                    .map(|found| (found.token.identity(), found.expires_at_ms))
            })
            .collect();
        let expected: Vec<_> = proposed
            .iter()
            .map(|lease| (lease.token.identity(), lease.expires_at_ms))
            .collect();
        if !readback_confirms_batch(observed.len() as u64, &returned, &expected) {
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

    // formal: core — Renew the owners only if every captured one is present and unchanged. | MongoDB driver | The filter repeats the check in the store. | agent_ownership::store_renewal_rules::batch_is_complete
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
            let lease =
                records::owner_from(owner, S::require_version).map_err(AttemptError::Domain)?;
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
                let end = lease_end_ms(now.timestamp_millis(), DEFAULT_LEASE_MS)
                    .ok_or_else(|| AttemptError::Domain(invalid("batch renewal time overflow")))?;
                expiry = Some(end);
            }
        }
        drop(cursor);
        diagnostic.phase("fence_member");
        let write = MemberWrite {
            operation: "renew_batch",
            member: set.instance,
            prior_member: None,
            owner: None,
        };
        let trace = S::trace_write(write, session.id());
        let fence = self
            .members
            .update_one(
                live_member(set.instance, set.tokens.len()),
                doc! {"$inc": {"renewal_revision": 1_i64}},
            )
            .session(&mut *session);
        let member = S::observe_write(trace, fence, |result| result.matched_count).await?;
        if !owner_write_matched(member.matched_count) {
            return Err(AttemptError::Domain(OwnershipError::Stale));
        }
        let Some(expires_at_ms) = expiry else {
            return Ok(Attempt::PartialMatch);
        };
        let named: Vec<_> = set.tokens.iter().map(OwnershipToken::identity).collect();
        let returned: Vec<_> = set
            .tokens
            .iter()
            .map(|token| owners.get(&token.agent_id).map(OwnershipToken::identity))
            .collect();
        if !batch_is_complete(owners.len() as u64, &returned, &named) {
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
        if !batch_is_complete(updated.matched_count, &returned, &named) {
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

// formal: no decision — Build the filter of a live member with room for the batch.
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

// formal: core — Match each captured lease exactly while its resource has not ended. | BSON and MongoDB driver | The filter compares the server time with the stored deadlines. | agent_ownership::store_renewal_rules::terminal_statuses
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
    let terminal = match terminal_statuses(resource) {
        TerminalStatuses::Delivery => vec![
            cma_types::operation_keys::OutboxStatus::Settled.as_str(),
            cma_types::operation_keys::OutboxStatus::DeadLetter.as_str(),
        ],
        TerminalStatuses::Workload => cma_sandbox_domain::status::TERMINAL_STATUS_NAMES.to_vec(),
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
    let bytes = filter.to_vec().map_err(invalid)?.len();
    if !command_fits(bytes, 12 * 1024 * 1024) {
        return Err(invalid(
            "lifecycle lease renewal exceeds the command size budget",
        ));
    }
    Ok(filter)
}
