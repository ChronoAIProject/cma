use super::admission::MemberPermit;
use super::coalescing::ChallengeWaiter;
use super::{renewal_diagnostics::RenewalDiagnostic, *};
use crate::store::member_write_diagnostics::MemberWrite;
use crate::store::transaction_terminal::{
    with_member_permit_until_settled, AdmittedTransaction, GuardedTerminal as _,
};
use layer2_core::agent_ownership::{RenewalBatch, MAX_RENEWAL_BATCH, STORE_DEADLINE_MS};
use mongodb::bson::Bson;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

struct Chunk<'a> {
    instance: &'a str,
    tokens: &'a [OwnershipToken],
    owners: Document,
}

impl<'a> Chunk<'a> {
    fn new(tokens: &'a [OwnershipToken]) -> Result<Self, OwnershipError> {
        let first = tokens
            .first()
            .ok_or_else(|| invalid("empty renewal batch"))?;
        if tokens.len() > MAX_RENEWAL_BATCH || first.instance_id.is_empty() {
            return Err(invalid("invalid renewal batch size or member"));
        }
        let mut ids = BTreeSet::new();
        let mut predicates = Vec::with_capacity(tokens.len());
        for token in tokens {
            if token.instance_id != first.instance_id || !ids.insert(&token.agent_id) {
                return Err(invalid(
                    "batch renewal requires distinct Agents for one member",
                ));
            }
            predicates.push(token_filter(token)?);
        }
        Ok(Self {
            instance: &first.instance_id,
            tokens,
            owners: doc! {"$or": predicates},
        })
    }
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
        cutoff: Option<Instant>,
    ) -> Result<RenewalBatch, OwnershipError> {
        let chunk = Chunk::new(tokens)?;
        let mut diagnostic = RenewalDiagnostic::for_batch(chunk.tokens);
        let started = Instant::now();
        let store_deadline = started + Duration::from_millis(STORE_DEADLINE_MS);
        let deadline = cutoff.map_or(store_deadline, |cutoff| cutoff.min(store_deadline));
        if self.uses_member_admission(chunk.instance) {
            diagnostic.observe_admission(started, deadline);
        }
        let covered_tokens = self
            .orders_member_writes_by_deadline(chunk.instance)
            .then(|| Arc::from(tokens));
        let shares_renewals = covered_tokens.is_some();
        let mut challenges = Vec::new();
        let result = tokio::time::timeout_at(
            deadline,
            self.renew_batch_with_retry(
                &chunk,
                &mut diagnostic,
                deadline,
                cutoff.is_some() || shares_renewals,
                covered_tokens,
                &mut challenges,
            ),
        )
        .await;
        let outcome = match &result {
            Ok(Ok(_)) if shares_renewals && Instant::now() >= deadline => {
                Some("transaction_deadline")
            }
            Ok(Err(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
            Err(_) => Some("transaction_deadline"),
            _ => None,
        };
        diagnostic.finish(outcome);
        let result = match result {
            Ok(result) if outcome != Some("transaction_deadline") => result,
            _ => Err(unavailable("Agent ownership batch exceeded its deadline")),
        };
        for challenge in challenges {
            challenge.finish(&result);
        }
        result
    }

    async fn renew_batch_with_retry(
        &self,
        chunk: &Chunk<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        deadline: Instant,
        enforce_cutoff: bool,
        covered_tokens: Option<Arc<[OwnershipToken]>>,
        challenges: &mut Vec<ChallengeWaiter>,
    ) -> Result<RenewalBatch, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        loop {
            diagnostic.phase("member_admission");
            let mut permit = self
                .admit_batch_renewal(chunk.instance, deadline, covered_tokens.clone())
                .await
                .map_err(unavailable)?;
            if let Some(permit) = &mut permit {
                let permit_id = permit.diagnostic_id();
                let mut participants = permit.take_challenges();
                for participant in &mut participants {
                    participant.joined(permit_id);
                }
                challenges.extend(participants);
            }
            diagnostic.phase("start_session");
            let mut session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| diagnostic.driver_error(error))
                .map_err(unavailable)?;
            if enforce_cutoff && Instant::now() >= deadline {
                return Err(unavailable("Agent ownership batch exceeded its deadline"));
            }
            let permit_id = permit.as_ref().and_then(MemberPermit::diagnostic_id);
            challenges
                .retain(|waiter| !waiter.reply.is_closed() && waiter.trace.is_live(Instant::now()));
            for challenge in challenges.iter_mut() {
                challenge.dispatch(permit_id);
            }
            let aborted = match with_member_permit_until_settled(
                permit.map(|permit| AdmittedTransaction::new(permit, &session)),
                self.batch_transaction(chunk, diagnostic, &mut session),
                |result| {
                    covered_tokens.is_none()
                        || !matches!(result, Err(OwnershipError::Unavailable(_)))
                },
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
        chunk: &Chunk<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        diagnostic.start_attempt();
        diagnostic.phase("start_transaction");
        let attempt = match start_transaction(session).await {
            Ok(()) => self.renew_batch_attempt(chunk, diagnostic, session).await,
            Err(error) => Err(AttemptError::Driver(error)),
        };
        match attempt {
            Ok(Attempt::PartialMatch) => {
                confirm_partial_abort(session, diagnostic).await?;
                Ok(AttemptOutcome::Finished(RenewalBatch::PartialMatchAborted))
            }
            Ok(Attempt::Updated(leases)) => {
                diagnostic.phase("commit");
                match commit_transaction(session).await {
                    CommitOutcome::Committed => {
                        Ok(AttemptOutcome::Finished(RenewalBatch::Committed(leases)))
                    }
                    CommitOutcome::Retry(error) => {
                        diagnostic.driver_error(&error);
                        Ok(AttemptOutcome::Retry(error))
                    }
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        diagnostic.driver_error(&error);
                        Err(unavailable(error))
                    }
                }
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

    async fn renew_batch_attempt(
        &self,
        chunk: &Chunk<'_>,
        diagnostic: &mut RenewalDiagnostic<'_>,
        session: &mut ClientSession,
    ) -> Result<Attempt, AttemptError> {
        diagnostic.phase("read_member");
        self.open_with_read(chunk.instance, session).await?;
        diagnostic.phase("fence_member");
        let trace = MemberWrite::start(
            "renew_batch",
            chunk.instance,
            None,
            None,
            Some(session.id()),
        );
        let member = trace.observe(self.members.update_one(
            doc! {"_id": chunk.instance, "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]}},
            doc! {"$inc": {"renewal_revision": 1_i64}},
        ).session(&mut *session)).await?;
        if member.matched_count != 1 {
            return Err(AttemptError::Domain(OwnershipError::Stale));
        }
        diagnostic.phase("renew_owners");
        let updated = self
            .owners
            .update_many(
                chunk.owners.clone(),
                vec![doc! {"$set": {"expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]}}}],
            )
            .session(&mut *session)
            .await?;
        if updated.matched_count != chunk.tokens.len() as u64 {
            return Ok(Attempt::PartialMatch);
        }
        diagnostic.phase("read_owners");
        let mut cursor = self
            .owners
            .find(chunk.owners.clone())
            .session(&mut *session)
            .await?;
        let mut leases = BTreeMap::new();
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let lease = owner_from(&row).map_err(AttemptError::Domain)?;
            if leases.insert(lease.token.agent_id.clone(), lease).is_some() {
                return Err(AttemptError::Domain(invalid(
                    "duplicate batch renewal result",
                )));
            }
        }
        let mut ordered = Vec::with_capacity(chunk.tokens.len());
        for token in chunk.tokens {
            let lease = leases
                .remove(&token.agent_id)
                .filter(|lease| lease.token == *token)
                .ok_or_else(|| {
                    AttemptError::Domain(invalid("missing exact batch renewal result"))
                })?;
            ordered.push(lease);
        }
        if !leases.is_empty() {
            return Err(AttemptError::Domain(invalid(
                "unexpected batch renewal result",
            )));
        }
        Ok(Attempt::Updated(ordered))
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
