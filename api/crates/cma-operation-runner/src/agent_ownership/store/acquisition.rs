use super::{
    renewal_diagnostics::RenewalDiagnostic,
    settlement::{settle_commit, settle_failure},
    *,
};
use crate::agent_ownership::{
    acquisition_ops::{self, owner_write_matched, OwnerAttemptError, OwnerAttemptPort},
    acquisition_rules::{
        incumbent, names_candidate, next_epoch, owner_row_exists, prior_permit_is_needed,
        protocol_is_current, refused_permit_wrote_nothing, releases_prior_slot, reservation,
        takeover_names_owner, AttemptStep, Incumbent, OwnerChange,
    },
    incarnation::terminated_incarnation_filter,
    store_renewal_rules::{admitted_renewal, next_retry_delay_ms, renewal_failure, RenewalEnd},
};
use mongodb::options::ReturnDocument;

enum Change<'a> {
    Acquire(&'a AgentPlacementTarget, &'a str, &'a dyn ParentPlacement),
    Renew(&'a OwnershipToken),
    Release(&'a OwnershipToken),
}

/// The progress of a renewal. An acquisition or a release keeps none.
struct Progress<'a>(Option<RenewalDiagnostic<'a>>);

impl<'a> Progress<'a> {
    // formal: no decision — Pass an event to the record if there is one.
    fn note(&mut self, event: impl FnMut(&mut RenewalDiagnostic<'a>)) {
        self.0.iter_mut().for_each(event);
    }
}

enum AttemptError {
    Owner(OwnerAttemptError),
    NeedPriorPermit(String),
}

enum AttemptOutcome {
    Finished(Option<OwnershipLease>),
    Retry(mongodb::error::Error),
    ReacquirePrior(String),
}

impl From<OwnershipError> for AttemptError {
    // formal: no decision — Keep the domain error.
    fn from(error: OwnershipError) -> Self {
        Self::Owner(OwnerAttemptError::Domain(error))
    }
}

impl From<mongodb::error::Error> for AttemptError {
    // formal: no decision — Keep the driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Owner(OwnerAttemptError::Driver(error))
    }
}

impl From<OwnerAttemptError> for AttemptError {
    // formal: no decision — Preserve the domain or driver error for transaction settlement.
    fn from(error: OwnerAttemptError) -> Self {
        Self::Owner(error)
    }
}

struct OwnerTransaction<'a, S> {
    store: &'a MongoAgentOwnership<S>,
    session: &'a mut ClientSession,
}

impl<S: OwnershipSession> OwnerAttemptPort for OwnerTransaction<'_, S> {
    // formal: blocked — Open the first command on the caller's existing session for renew_attempt and release_attempt. | acquisition_ops::renewal_reads_then_fences_then_renews_the_exact_owner
    async fn open_with_read(&mut self, instance: &str) -> mongodb::error::Result<()> {
        self.store.open_with_read(instance, self.session).await
    }

    // formal: blocked — Observe the matched count on the existing session; Runner applies owner_write_matched. | acquisition_ops::renewal_reads_then_fences_then_renews_the_exact_owner
    async fn write_member(
        &mut self,
        operation: &'static str,
        instance: &str,
        token: Option<&OwnershipToken>,
        command: impl FnOnce() -> (Document, Document) + Send,
    ) -> mongodb::error::Result<u64> {
        let write = MemberWrite {
            operation,
            member: instance,
            prior_member: None,
            owner: token,
        };
        let trace = S::trace_write(write, self.session.id());
        let (filter, change) = command();
        let update = self
            .store
            .members
            .update_one(filter, change)
            .session(&mut *self.session);
        S::observe_write(trace, update, |result| result.matched_count)
            .await
            .map(|result| result.matched_count)
    }

    // formal: blocked — Return the driver's post-image on the existing session for renewed_owner_row. | acquisition_ops::renewal_reads_then_fences_then_renews_the_exact_owner
    async fn renew_owner(
        &mut self,
        filter: Document,
        change: Vec<Document>,
    ) -> mongodb::error::Result<Option<Document>> {
        self.store
            .owners
            .find_one_and_update(filter, change)
            .return_document(ReturnDocument::After)
            .session(&mut *self.session)
            .await
    }

    // formal: blocked — Return the driver's matched count on the existing session for owner_write_matched. | acquisition_ops::release_accepts_the_expired_exact_token_and_only_decrements_once
    async fn release_owner(
        &mut self,
        filter: Document,
        change: Document,
    ) -> mongodb::error::Result<u64> {
        self.store
            .owners
            .update_one(filter, change)
            .session(&mut *self.session)
            .await
            .map(|result| result.matched_count)
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: core — Seed the permanent row unless the admission sample does it, then change its owner. | MongoDB driver | The unique row id refuses the second insert. | agent_ownership::acquisition_rules::owner_row_exists
    pub(super) async fn acquire_owner(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
        placement: &dyn ParentPlacement,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        if self.admission.is_none() {
            self.ensure_owner_row(&target.agent_id).await?;
        }
        self.change(
            Change::Acquire(target, instance, placement),
            Progress(None),
            None,
        )
        .await
    }

    // formal: core — Insert the permanent row once and accept a row that is already there. | MongoDB driver | The unique row id refuses the second insert. | agent_ownership::acquisition_rules::owner_row_exists
    async fn ensure_owner_row(&self, id: &AgentId) -> Result<(), OwnershipError> {
        // Seed once, outside the transaction. Duplicate concurrent inserts do
        // not grant authority. This row and its epoch are never TTL-deleted.
        let seeded = self.owners.update_one(doc! {"_id": id.as_str()}, doc! {
            "$setOnInsert": {
                "document_schema_version": 1_i64, "protocol": i64::from(PROTOCOL_VERSION),
                "epoch": 0_i64, "instance_id": mongodb::bson::Bson::Null,
                "expires_at": mongodb::bson::DateTime::from_millis(0), "effect_revision": 0_i64,
            },
        }).upsert(true).await;
        let duplicate = seeded.as_ref().err().map(is_duplicate_key);
        match seeded {
            Err(error) if !owner_row_exists(duplicate) => Err(unavailable(error)),
            _ => Ok(()),
        }
    }

    // formal: core — Return the stored owner only if it is this candidate. | MongoDB driver | The write orders this read after an outstanding acquisition. | agent_ownership::acquisition_rules::names_candidate
    pub(super) async fn reconcile_owner_acquisition(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipToken>, OwnershipError> {
        self.ensure_owner_row(id).await?;
        // This majority write conflicts with an outstanding acquisition on
        // the same row. A read alone may precede that transaction's commit.
        let row = self
            .owners
            .find_one_and_update(
                doc! {"_id": id.as_str(), "protocol": i64::from(PROTOCOL_VERSION)},
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::IncompatibleProtocol)?;
        S::require_version(&row).map_err(invalid)?;
        if names_candidate(row.get_str("instance_id").ok(), instance) {
            Ok(Some(records::owner_from(&row, S::require_version)?.token))
        } else {
            Ok(None)
        }
    }

    // formal: core — Renew one exact owner and report a missing permit as an unavailable store. | MongoDB driver and tokio clock | The renewal returns nothing only without a permit. | agent_ownership::store_renewal_rules::admitted_renewal
    pub(super) async fn renew_admitted_owner(
        &self,
        token: &OwnershipToken,
    ) -> Result<OwnershipLease, OwnershipError> {
        let renewed = self.renew_owner_until(token, None).await;
        admitted_renewal(renewed, "renewal admission deadline exceeded".into())
    }

    // formal: core — Renew one exact owner until the caller's cutoff and record how it ended. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::store_renewal_rules::renewal_failure
    pub(super) async fn renew_owner_until(
        &self,
        token: &OwnershipToken,
        until: Option<Instant>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.change(
            Change::Renew(token),
            Progress(Some(RenewalDiagnostic::new(token))),
            until,
        )
        .await
    }

    // formal: core — Release one exact owner within the one deadline of a change. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::store_renewal_rules::renewal_failure
    pub(super) async fn release_owner(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.change(Change::Release(token), Progress(None), None)
            .await
            .map(|_| ())
    }

    // formal: core — Bound the whole change by one deadline and record how a renewal ended. | MongoDB driver and tokio clock | The timeout bounds the wait itself. | agent_ownership::store_renewal_rules::renewal_failure
    async fn change(
        &self,
        change: Change<'_>,
        mut progress: Progress<'_>,
        challenge: Option<Instant>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut last_conflict = None;
        let started = Instant::now();
        // The challenge already bounds admission, the write and its reply.
        // Queueing must consume that same window, even before a first attempt.
        let deadline = challenge.unwrap_or(started + Duration::from_millis(STORE_DEADLINE_MS));
        progress.note(|record| {
            if self.uses_member_admission(&record.token().instance_id) {
                record.observe_admission(started, deadline);
            }
        });
        let result = tokio::time::timeout_at(
            deadline,
            self.change_with_retry(&change, &mut progress, &mut last_conflict, deadline),
        )
        .await;
        let failure = renewal_failure(match &result {
            Ok(Ok(Some(_))) => RenewalEnd::Leased,
            Ok(Ok(None)) => RenewalEnd::Unadmitted,
            Ok(Err(OwnershipError::Stale)) => RenewalEnd::Stale,
            Ok(Err(OwnershipError::IncompatibleProtocol)) => RenewalEnd::Incompatible,
            Ok(Err(OwnershipError::Invalid(_))) => RenewalEnd::Invalid,
            Ok(Err(OwnershipError::Unavailable(_))) => RenewalEnd::Unavailable,
            Err(_) => RenewalEnd::Elapsed,
        });
        progress.note(|record| record.finish(failure));
        match result {
            Ok(result) => result,
            Err(_) => Err(unavailable(match last_conflict {
                Some(error) => format!(
                    "Agent ownership transaction exceeded its deadline after a known abort: {error}"
                ),
                None => "Agent ownership transaction exceeded its deadline".into(),
            })),
        }
    }

    // Read the binding, owner and exact termination proof at one server time.
    // This is also the pre-admission read. Only a live incumbent can finish
    // there; every takeover repeats the same check in the write transaction.
    // formal: no decision — Read the binding, the owner and its termination at one server time.
    fn acquisition_view(&self, target: &AgentPlacementTarget) -> Vec<Document> {
        let parent = target.sandbox_id.as_str();
        let shard_id = i32::from(sandbox_shard_id(parent));
        let agent = doc! {"_id": target.agent_id.as_str(), "$expr": {"$and": [
            {"$eq": [{"$type": "$sandbox_id"}, "string"]},
            {"$eq": ["$sandbox_id", {"$literal": parent}]},
            {"$eq": [{"$type": "$record.sandbox_id"}, "string"]},
            {"$eq": ["$record.sandbox_id", {"$literal": parent}]},
            {"$in": [{"$type": "$shard_id"}, ["int", "long"]]},
            {"$eq": ["$shard_id", shard_id]},
        ]}};
        vec![
            doc! {"$match": agent},
            doc! {"$project": {"_id": 1}},
            doc! {"$lookup": {
                "from": OWNERS, "localField": "_id", "foreignField": "_id", "as": "owner",
            }},
            doc! {"$set": {"owner": {"$first": "$owner"}}},
            doc! {"$lookup": {
                "from": MEMBERS, "localField": "owner.instance_id", "foreignField": "_id",
                "pipeline": [{"$match": terminated_incarnation_filter()}, {"$project": {"_id": 1}}],
                "as": "terminated",
            }},
            doc! {"$project": {
                "owner": 1, "terminated": {"$ne": ["$terminated", []]},
                "live": {"$and": [
                    {"$eq": [{"$type": "$owner.instance_id"}, "string"]},
                    {"$gt": ["$owner.expires_at", "$$NOW"]},
                ]},
            }},
        ]
    }

    // formal: core — Settle a live incumbent, take the permits that the change needs and repeat only a known abort. | MongoDB driver and tokio clock | The deadline of the change covers every attempt. | agent_ownership::acquisition_rules::incumbent
    async fn change_with_retry(
        &self,
        change: &Change<'_>,
        progress: &mut Progress<'_>,
        last_conflict: &mut Option<String>,
        deadline: Instant,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut delay_ms = 5;
        let mut transfer_from = match change {
            Change::Acquire(target, instance, _) if self.admission.is_some() => {
                let view = self
                    .database
                    .collection::<Document>(S::TABLES.agent)
                    .aggregate(self.acquisition_view(target))
                    .read_concern(mongodb::options::ReadConcern::snapshot())
                    .await
                    .map_err(unavailable)?
                    .try_next()
                    .await
                    .map_err(unavailable)?
                    .ok_or(OwnershipError::Stale)?;
                match view.get_document("owner") {
                    Ok(row) => {
                        let live = view.get_bool("live").map_err(invalid)?;
                        let lease = live
                            .then(|| records::owner_from(row, S::require_version))
                            .transpose()?;
                        let terminated = view.get_bool("terminated").map_err(invalid)?;
                        let previous = row.get_str("instance_id").ok();
                        match incumbent(live, terminated, previous, instance) {
                            Incumbent::Candidate => return Ok(lease),
                            Incumbent::Other => return Ok(None),
                            Incumbent::Open => previous.map(str::to_owned),
                        }
                    }
                    Err(_) => {
                        self.ensure_owner_row(&target.agent_id).await?;
                        None
                    }
                }
            }
            _ => None,
        };
        loop {
            progress.note(|record| record.phase("member_admission"));
            let (kind, member, operation) = match change {
                Change::Acquire(_, member, _) => (OwnerChange::Acquire, *member, "acquire"),
                Change::Renew(token) => (OwnerChange::Renew, token.instance_id.as_str(), "renew"),
                Change::Release(token) => {
                    (OwnerChange::Release, token.instance_id.as_str(), "release")
                }
            };
            let admitted_prior = match change {
                Change::Acquire(_, instance, _)
                    if prior_permit_is_needed(
                        transfer_from.as_deref(),
                        instance,
                        self.admitted_member(),
                        None,
                    ) =>
                {
                    transfer_from.as_deref()
                }
                _ => None,
            };
            let permits = match admitted_prior {
                Some(prior) => self
                    .admit_member_writes(&[prior, member], deadline, operation)
                    .await
                    .map_err(unavailable)?,
                None => match self
                    .admit_member_writes(&[member], deadline, operation)
                    .await
                {
                    Ok(permits) => permits,
                    // No session was opened. Preserve that proof for retirement
                    // without misclassifying a timeout after an attempted write.
                    Err(_) if refused_permit_wrote_nothing(kind, last_conflict.as_deref()) => {
                        return Ok(None)
                    }
                    Err(error) => return Err(unavailable(error)),
                },
            };
            progress.note(|record| record.phase("start_session"));
            let session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| progress.note(|record| record.driver_error(error)))
                .map_err(unavailable)?;
            let mut session = S::from(session);
            let admission = (!permits.is_empty()).then(|| S::hold(permits, &session));
            match S::run(
                admission,
                self.change_attempt(change, progress, admitted_prior, &mut session),
                |_| true,
            )
            .await?
            {
                AttemptOutcome::Finished(result) => return Ok(result),
                AttemptOutcome::ReacquirePrior(prior) => {
                    transfer_from = Some(prior);
                }
                AttemptOutcome::Retry(error) => {
                    let backoff = Instant::now();
                    // A competing transaction can retain the shared member row across retries.
                    *last_conflict = Some(error.to_string());
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    delay_ms = next_retry_delay_ms(delay_ms, 100);
                    let waited = backoff.elapsed();
                    progress.note(|record| record.backoff_completed(waited));
                }
            }
        }
    }

    // formal: core — Finish only on a confirmed commit and hand back a known abort. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    async fn change_attempt(
        &self,
        change: &Change<'_>,
        progress: &mut Progress<'_>,
        admitted_prior: Option<&str>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        progress.note(RenewalDiagnostic::start_attempt);
        progress.note(|record| record.phase("start_transaction"));
        let result = match S::start(session).await {
            Ok(()) => match change {
                Change::Acquire(t, m, p) => {
                    self.acquire_attempt(t, m, *p, admitted_prior, session)
                        .await
                }
                Change::Renew(token) => {
                    let mut transaction = OwnerTransaction {
                        store: self,
                        session,
                    };
                    acquisition_ops::renew_attempt(
                        &mut transaction,
                        token,
                        |phase| progress.note(|record| record.phase(phase)),
                        S::require_version,
                    )
                    .await
                    .map(Some)
                    .map_err(AttemptError::from)
                }
                Change::Release(token) => {
                    let mut transaction = OwnerTransaction {
                        store: self,
                        session,
                    };
                    acquisition_ops::release_attempt(&mut transaction, token)
                        .await
                        .map_err(AttemptError::from)
                }
            },
            Err(error) => Err(AttemptError::from(error)),
        };
        let result = match result {
            Ok(result) => result,
            Err(AttemptError::NeedPriorPermit(prior)) => {
                let _ = S::abort(session).await;
                return Ok(AttemptOutcome::ReacquirePrior(prior));
            }
            Err(AttemptError::Owner(OwnerAttemptError::Domain(error))) => {
                let _ = S::abort(session).await;
                return Err(error);
            }
            Err(AttemptError::Owner(OwnerAttemptError::Driver(error))) => {
                progress.note(|record| record.driver_error(&error));
                let _ = S::abort(session).await;
                return settle_failure(error)
                    .map(AttemptOutcome::Retry)
                    .map_err(unavailable);
            }
        };
        progress.note(|record| record.phase("commit"));
        match settle_commit(S::commit(session).await) {
            AttemptStep::Finish => Ok(AttemptOutcome::Finished(result)),
            AttemptStep::Repeat(error) => {
                progress.note(|record| record.driver_error(&error));
                Ok(AttemptOutcome::Retry(error))
            }
            // Never expose a token whose majority commit is uncertain.
            AttemptStep::Unavailable(error) => {
                progress.note(|record| record.driver_error(&error));
                Err(unavailable(error))
            }
        }
    }

    // formal: core — Check the incumbent again, reserve the slot, raise the epoch and take the row in one transaction. | MongoDB driver | The filter repeats the check in the store. | agent_ownership::acquisition_rules::incumbent
    async fn acquire_attempt(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
        placement: &dyn ParentPlacement,
        admitted_prior: Option<&str>,
        session: &mut ClientSession,
    ) -> Result<Option<OwnershipLease>, AttemptError> {
        let id = &target.agent_id;
        let view = self
            .database
            .collection::<Document>(S::TABLES.agent)
            .aggregate(self.acquisition_view(target))
            .session(&mut *session)
            .await?
            .stream(&mut *session)
            .try_next()
            .await?
            .ok_or(OwnershipError::Stale)?;
        let row = view
            .get_document("owner")
            .map_err(|_| OwnershipError::Stale)?;
        S::require_version(row).map_err(invalid)?;
        if !protocol_is_current(row.get_i64("protocol").map_err(invalid)?) {
            return Err(OwnershipError::IncompatibleProtocol.into());
        }
        let epoch = row.get_i64("epoch").map_err(invalid)?;
        let previous = row.get_str("instance_id").ok();
        let live = view.get_bool("live").map_err(invalid)?;
        let terminated = view.get_bool("terminated").map_err(invalid)?;
        match incumbent(live, terminated, previous, instance) {
            Incumbent::Candidate => return Ok(Some(records::owner_from(row, S::require_version)?)),
            Incumbent::Other => return Ok(None),
            Incumbent::Open => {}
        }
        // Each retry selects from a fresh store sample after checking the incumbent.
        let membership = self.current_membership().await?;
        let preferred = placement
            .preferred_member(&target.sandbox_id, &membership)?
            .map(|member| member.instance_id.as_str());
        if !names_candidate(preferred, instance) {
            return Ok(None);
        }
        // The expired row still occupies one slot on its previous member. A
        // same-member reclaim replaces it atomically, even at the load limit.
        let reserved = reservation(previous, instance);
        let releases = releases_prior_slot(previous, instance);
        let prior_member = if releases { previous } else { None };
        if prior_permit_is_needed(previous, instance, self.admitted_member(), admitted_prior) {
            let prior = previous.unwrap_or_default().to_owned();
            return Err(AttemptError::NeedPriorPermit(prior));
        }
        let (operation, within_limit) = if reserved.reclaims {
            ("reclaim", "$lte")
        } else {
            ("acquire", "$lt")
        };
        let write = MemberWrite {
            operation,
            member: instance,
            prior_member,
            owner: None,
        };
        let trace = S::trace_write(write, session.id());
        let reserve = self
            .members
            .update_one(
                doc! {
                    "_id": instance, "protocol": i64::from(PROTOCOL_VERSION), "draining": false,
                    "$expr": {"$and": [
                        {"$gt": ["$expires_at", "$$NOW"]},
                        {within_limit: ["$owned_agents", "$max_owned_agents"]},
                    ]},
                },
                doc! {"$inc": {"owned_agents": reserved.slots, "renewal_revision": 1_i64}},
            )
            .session(&mut *session);
        let member = S::observe_write(trace, reserve, |result| result.matched_count).await?;
        if !owner_write_matched(member.matched_count) {
            return Ok(None);
        }
        let next_epoch = next_epoch(epoch).ok_or_else(|| invalid("ownership epoch exhausted"))?;
        let owner_filter = if takeover_names_owner(live, terminated, previous) {
            doc! {
                "_id": id.as_str(), "epoch": epoch,
                "instance_id": previous,
            }
        } else {
            doc! {
                "_id": id.as_str(), "epoch": epoch,
                "$expr": {"$lte": ["$expires_at", "$$NOW"]},
            }
        };
        let acquired = self
            .owners
            .find_one_and_update(
                owner_filter,
                vec![doc! {"$set": {
                    "instance_id": {"$literal": instance}, "epoch": next_epoch,
                    "expires_at": {"$add": ["$$NOW", DEFAULT_LEASE_MS as i64]},
                }}],
            )
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await;
        S::record_acquisition(acquisition_ops::acquisition_outcome(&acquired));
        let acquired = acquired?.ok_or(OwnershipError::Stale)?;
        if let Some(previous) = prior_member {
            let mut transaction = OwnerTransaction {
                store: self,
                session,
            };
            acquisition_ops::decrement(&mut transaction, "transfer_release", previous).await?;
        }
        Ok(Some(records::owner_from(&acquired, S::require_version)?))
    }
}
