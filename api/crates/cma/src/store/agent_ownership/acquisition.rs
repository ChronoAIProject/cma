use super::{renewal_diagnostics::RenewalDiagnostic, *};
use crate::store::member_write_diagnostics::MemberWrite;
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
use layer2_core::{
    agent_ownership::{AgentPlacementTarget, ParentPlacement, STORE_DEADLINE_MS},
    sandbox_shard_id,
};
use mongodb::options::ReturnDocument;
use std::time::Duration;
use tokio::time::Instant;

mod ops;
use ops::acquisition_outcome;

enum Change<'a> {
    Acquire(&'a AgentPlacementTarget, &'a str, &'a dyn ParentPlacement),
    Renew(RenewalDiagnostic<'a>),
    Release(&'a OwnershipToken),
}

impl<'a> Change<'a> {
    fn renewal(&mut self) -> Option<&mut RenewalDiagnostic<'a>> {
        match self {
            Self::Renew(diagnostic) => Some(diagnostic),
            _ => None,
        }
    }

    fn phase(&mut self, phase: &'static str) {
        if let Some(diagnostic) = self.renewal() {
            diagnostic.phase(phase);
        }
    }

    fn driver_error(&mut self, error: &mongodb::error::Error) {
        if let Some(diagnostic) = self.renewal() {
            diagnostic.driver_error(error);
        }
    }
}

enum AttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
    NeedPriorPermit(String),
}

enum AttemptOutcome {
    Finished(Option<OwnershipLease>),
    Retry(mongodb::error::Error),
    ReacquirePrior(String),
}

impl From<OwnershipError> for AttemptError {
    fn from(error: OwnershipError) -> Self {
        Self::Domain(error)
    }
}

impl From<mongodb::error::Error> for AttemptError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl MongoAgentOwnership {
    pub(super) async fn acquire_owner(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
        placement: &dyn ParentPlacement,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        if self.admission.is_none() {
            self.ensure_owner_row(&target.agent_id).await?;
        }
        self.change(Change::Acquire(target, instance, placement), None)
            .await
    }

    async fn ensure_owner_row(&self, id: &AgentId) -> Result<(), OwnershipError> {
        // Seed once, outside the transaction. Duplicate concurrent inserts do
        // not grant authority. This row and its epoch are never TTL-deleted.
        if let Err(error) = self.owners.update_one(doc! {"_id": id.as_str()}, doc! {
            "$setOnInsert": {
                "document_schema_version": 1_i64, "protocol": i64::from(PROTOCOL_VERSION),
                "epoch": 0_i64, "instance_id": mongodb::bson::Bson::Null,
                "expires_at": mongodb::bson::DateTime::from_millis(0), "effect_revision": 0_i64,
            },
        }).upsert(true).await {
            if !is_duplicate_key(&error) {
                return Err(unavailable(error));
            }
        }
        Ok(())
    }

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
        super::super::sandbox_mongo::require_version(&row).map_err(invalid)?;
        if row.get_str("instance_id").ok() == Some(instance) {
            Ok(Some(owner_from(&row)?.token))
        } else {
            Ok(None)
        }
    }

    pub(super) async fn renew_owner_until(
        &self,
        token: &OwnershipToken,
        until: Option<Instant>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.change(Change::Renew(RenewalDiagnostic::new(token)), until)
            .await
    }

    pub(super) async fn release_owner(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.change(Change::Release(token), None).await.map(|_| ())
    }

    async fn change(
        &self,
        mut change: Change<'_>,
        challenge: Option<Instant>,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut last_conflict = None;
        let started = Instant::now();
        // The challenge already bounds admission, the write and its reply.
        // Queueing must consume that same window, even before a first attempt.
        let deadline = challenge.unwrap_or(started + Duration::from_millis(STORE_DEADLINE_MS));
        if let Some(diagnostic) = change.renewal() {
            if self.uses_member_admission(&diagnostic.token().instance_id) {
                diagnostic.observe_admission(started, deadline);
            }
        }
        let result = tokio::time::timeout_at(
            deadline,
            self.change_with_retry(&mut change, &mut last_conflict, deadline),
        )
        .await;
        if let Some(diagnostic) = change.renewal() {
            let outcome = match &result {
                Ok(Ok(Some(_))) => None,
                Ok(Err(OwnershipError::Stale)) => Some("stale"),
                Ok(Err(OwnershipError::IncompatibleProtocol)) => Some("incompatible_protocol"),
                Ok(Err(OwnershipError::Invalid(_))) => Some("invalid_record"),
                Ok(Ok(None) | Err(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
                Err(_) => Some("transaction_deadline"),
            };
            diagnostic.finish(outcome);
        }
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

    async fn observe_placement(
        &self,
        target: &AgentPlacementTarget,
    ) -> Result<Document, OwnershipError> {
        self.database
            .collection::<Document>(super::super::sandbox_mongo::AGENTS)
            .aggregate(self.acquisition_view(target))
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .await
            .map_err(unavailable)?
            .try_next()
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::Stale)
    }

    async fn change_with_retry(
        &self,
        change: &mut Change<'_>,
        last_conflict: &mut Option<String>,
        deadline: Instant,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let mut delay = Duration::from_millis(5);
        let mut transfer_from = match change {
            Change::Acquire(target, instance, _) if self.admission.is_some() => {
                let view = self.observe_placement(target).await?;
                match view.get_document("owner") {
                    Ok(row) if view.get_bool("live").map_err(invalid)? => {
                        let lease = owner_from(row)?;
                        if lease.token.instance_id == *instance {
                            return Ok(Some(lease));
                        }
                        if !view.get_bool("terminated").map_err(invalid)? {
                            return Ok(None);
                        }
                        Some(lease.token.instance_id)
                    }
                    Ok(row) => row.get_str("instance_id").ok().map(str::to_owned),
                    Err(_) => {
                        self.ensure_owner_row(&target.agent_id).await?;
                        None
                    }
                }
            }
            _ => None,
        };
        loop {
            let (member, operation) = match change {
                Change::Acquire(_, member, _) => (*member, "acquire"),
                Change::Renew(diagnostic) => {
                    diagnostic.phase("member_admission");
                    (diagnostic.token().instance_id.as_str(), "renew")
                }
                Change::Release(token) => (token.instance_id.as_str(), "release"),
            };
            let admitted_prior = match change {
                Change::Acquire(_, instance, _) => transfer_from
                    .as_deref()
                    .filter(|prior| !prior.is_empty() && *prior != *instance),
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
                    Err(_) if matches!(change, Change::Renew(_)) && last_conflict.is_none() => {
                        return Ok(None)
                    }
                    Err(error) => return Err(unavailable(error)),
                },
            };
            change.phase("start_session");
            let session = self
                .client
                .start_session()
                .await
                .inspect_err(|error| change.driver_error(error))
                .map_err(unavailable)?;
            let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
            let admission =
                (!permits.is_empty()).then(|| AdmittedTransaction::with_permits(permits, &session));
            match with_member_permit(
                admission,
                self.change_attempt(change, admitted_prior, &mut session),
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
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_millis(100));
                    if let Some(diagnostic) = change.renewal() {
                        diagnostic.backoff_completed(backoff.elapsed());
                    }
                }
            }
        }
    }

    async fn change_attempt(
        &self,
        change: &mut Change<'_>,
        admitted_prior: Option<&str>,
        session: &mut ClientSession,
    ) -> Result<AttemptOutcome, OwnershipError> {
        if let Some(diagnostic) = change.renewal() {
            diagnostic.start_attempt();
        }
        change.phase("start_transaction");
        let result = match start_transaction(session).await {
            Ok(()) => match change {
                Change::Acquire(t, m, p) => {
                    self.acquire_attempt(t, m, *p, admitted_prior, session)
                        .await
                }
                Change::Renew(diagnostic) => {
                    self.renew_attempt(diagnostic, session).await.map(Some)
                }
                Change::Release(token) => self.release_attempt(token, session).await,
            },
            Err(error) => Err(AttemptError::Driver(error)),
        };
        let result = match result {
            Ok(result) => result,
            Err(AttemptError::NeedPriorPermit(prior)) => {
                let _ = session.abort_guarded().await;
                return Ok(AttemptOutcome::ReacquirePrior(prior));
            }
            Err(AttemptError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(AttemptError::Driver(error)) => {
                change.driver_error(&error);
                let _ = session.abort_guarded().await;
                return if known_aborted(&error) {
                    Ok(AttemptOutcome::Retry(error))
                } else {
                    Err(unavailable(error))
                };
            }
        };
        change.phase("commit");
        match commit_transaction(session).await {
            CommitOutcome::Committed => Ok(AttemptOutcome::Finished(result)),
            CommitOutcome::Retry(error) => {
                change.driver_error(&error);
                Ok(AttemptOutcome::Retry(error))
            }
            // Never expose a token whose majority commit is uncertain.
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                change.driver_error(&error);
                Err(unavailable(error))
            }
        }
    }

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
            .collection::<Document>(super::super::sandbox_mongo::AGENTS)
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
        super::super::sandbox_mongo::require_version(row).map_err(invalid)?;
        if row.get_i64("protocol").map_err(invalid)? != i64::from(PROTOCOL_VERSION) {
            return Err(OwnershipError::IncompatibleProtocol.into());
        }
        let epoch = row.get_i64("epoch").map_err(invalid)?;
        let previous = row.get_str("instance_id").ok();
        let incumbent_live = view.get_bool("live").map_err(invalid)?;
        let previous_terminated = incumbent_live && view.get_bool("terminated").map_err(invalid)?;
        if incumbent_live {
            if previous == Some(instance) {
                return Ok(Some(owner_from(row)?));
            }
            if !previous_terminated {
                return Ok(None);
            }
        }
        // Each retry selects from a fresh store sample after checking the incumbent.
        let membership = self.current_membership().await?;
        if placement
            .preferred_member(&target.sandbox_id, &membership)?
            .is_none_or(|member| member.instance_id != instance)
        {
            return Ok(None);
        }
        // The expired row still occupies one slot on its previous member. A
        // same-member reclaim replaces it atomically, even at the load limit.
        let reclaim = previous == Some(instance);
        let prior_member = previous.filter(|_| !reclaim);
        if let Some(prior) = prior_member.filter(|prior| {
            !prior.is_empty() && self.admission.is_some() && admitted_prior != Some(*prior)
        }) {
            return Err(AttemptError::NeedPriorPermit(prior.to_owned()));
        }
        let operation = if reclaim { "reclaim" } else { "acquire" };
        let trace = MemberWrite::start(operation, instance, prior_member, None, Some(session.id()));
        let reserved = trace.observe(self
            .members
            .update_one(
                doc! {
                    "_id": instance, "protocol": i64::from(PROTOCOL_VERSION), "draining": false,
                    "$expr": {"$and": [
                        {"$gt": ["$expires_at", "$$NOW"]},
                        {if reclaim { "$lte" } else { "$lt" }: ["$owned_agents", "$max_owned_agents"]},
                    ]},
                },
                doc! {"$inc": {"owned_agents": if reclaim { 0_i64 } else { 1_i64 }, "renewal_revision": 1_i64}},
            )
            .session(&mut *session))
            .await?;
        if reserved.matched_count != 1 {
            return Ok(None);
        }
        let next_epoch = epoch
            .checked_add(1)
            .filter(|next| *next > 0)
            .ok_or_else(|| invalid("ownership epoch exhausted"))?;
        let owner_filter = if let Some(prev) = previous.filter(|_| previous_terminated) {
            doc! {
                "_id": id.as_str(), "epoch": epoch,
                "instance_id": prev,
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
        record_cas(CasWorker::Ownership, acquisition_outcome(&acquired));
        let acquired = acquired?.ok_or(OwnershipError::Stale)?;
        if let Some(previous) = prior_member {
            self.decrement("transfer_release", previous, session)
                .await?;
        }
        Ok(Some(owner_from(&acquired)?))
    }
}
