//! Every worker mutation is conditional on its current, unexpired claim.
use super::super::creation_outcomes::publication::{claim_fence, live_claim};
use super::*;
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
use mongodb::{
    bson::Document,
    options::{ReturnDocument, UpdateModifications},
};

const LOST_CLAIM: StoreError = StoreError::RevisionConflict {
    expected: 0,
    actual: 1,
};

impl LifecycleLease {
    pub(in crate::store) fn filter(&self) -> Document {
        live_claim(&self.id, &self.token)
    }
}

fn retry_fields(delay_ms: i64) -> Document {
    doc! {
        "status": "queued",
        "retry_at": { "$add": ["$$NOW", delay_ms] },
        "lease_token": Bson::Null,
        "lease_expires_at": Bson::Null,
        "op_lease.holder": Bson::Null, "op_lease.member_bound": Bson::Null,
        "updated_at": "$$NOW",
    }
}

impl MongoAgentLifecycleStore {
    async fn finish_claim(
        &self,
        lease: &LifecycleLease,
        update: Document,
    ) -> Result<(), StoreError> {
        super::super::creation_outcomes::write_claimed_outcome(
            &self.operations.clone_with_type(),
            self.operations.client(),
            &lease.id,
            &lease.token,
            update,
        )
        .await?
        .then_some(())
        .ok_or(LOST_CLAIM)
    }

    /// Preserve all immutable input and admitted child IDs across transient
    /// dependency failures. Backoff is durable, bounded and claim-fenced.
    pub(crate) async fn retry(
        &self,
        lease: &LifecycleLease,
        attempts: u32,
    ) -> Result<(), StoreError> {
        let delay = Duration::from_secs((5_u64 << attempts.saturating_sub(1).min(4)).min(60));
        self.write(
            lease,
            vec![doc! { "$set": retry_fields(delay.as_millis() as i64) }],
        )
        .await
    }

    pub(crate) async fn retry_sandbox_quota(
        &self,
        lease: &LifecycleLease,
        prior_refusals: Option<u32>,
    ) -> Result<bool, StoreError> {
        let (delay_ms, refusals) = match prior_refusals {
            None => (5_000, 1_i64),
            Some(1) => (10_000, 2_i64),
            Some(_) => return Ok(false),
        };
        let mut filter = lease.filter();
        filter.insert("sandbox_id", Bson::Null);
        filter.insert("agent_id", Bson::Null);
        filter.insert(
            "sandbox_quota_refusals",
            prior_refusals.map_or(Bson::Null, |count| Bson::Int64(i64::from(count))),
        );
        let mut fields = retry_fields(delay_ms);
        fields.insert("sandbox_quota_refusals", refusals);
        self.write_matching(filter, vec![doc! { "$set": fields }])
            .await?;
        Ok(true)
    }

    async fn write(
        &self,
        lease: &LifecycleLease,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<(), StoreError> {
        self.write_matching(lease.filter(), update).await
    }

    async fn write_matching(
        &self,
        filter: Document,
        update: impl Into<UpdateModifications>,
    ) -> Result<(), StoreError> {
        self.update_claim(filter, update)
            .await?
            .then_some(())
            .ok_or(LOST_CLAIM)
    }

    async fn update_claim(
        &self,
        filter: Document,
        update: impl Into<UpdateModifications>,
    ) -> Result<bool, StoreError> {
        let (Ok(id), Ok(token)) = (filter.get_str("_id"), filter.get_str("lease_token")) else {
            return Err(StoreError::Malformed(
                "lifecycle mutation has no claim".into(),
            ));
        };
        let Some(fence) = claim_fence(token) else {
            return Ok(false);
        };
        let operations = self.operations.clone_with_type::<Document>();
        let mut session = self
            .operations
            .client()
            .start_session()
            .await
            .map_err(driver)?;
        let current = check_fence(&operations, &mut session, id, fence)
            .await
            .map_err(|error| match error {
                GuardedWriteError::Mongo(error) => driver(error),
                GuardedWriteError::Invalid(error) => StoreError::Malformed(error),
            })?;
        if current != FenceCheck::Current {
            return Ok(false);
        }
        // Include the observed fence in the CAS even if custody changes between
        // the guard read and the write. The caller's predicate checks server-time expiry.
        operations
            .update_one(
                doc! { "$and": [filter, doc! { "op_lease.op_fence": fence as i64 }] },
                update,
            )
            .session(&mut session)
            .await
            .map(|result| result.matched_count == 1)
            .map_err(driver)
    }

    pub(crate) async fn renew(&self, lease: &LifecycleLease) -> Result<(), StoreError> {
        self.write(
            lease,
            vec![doc! { "$set": {
                "lease_expires_at": { "$add": ["$$NOW", LEASE.as_millis() as i64] },
                "updated_at": "$$NOW",
            } }],
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn append_event(
        &self,
        lease: &LifecycleLease,
        sequence: u64,
        phase: &str,
        status: &str,
        message: &str,
    ) -> Result<(), StoreError> {
        let event = LifecycleEvent {
            sequence,
            phase: phase.to_owned(),
            status: status.to_owned(),
            message: message.to_owned(),
            occurred_at: now_rfc3339(),
        };
        let mut filter = lease.filter();
        filter.insert("events.sequence", doc! { "$ne": sequence as i64 });
        let applied = self.update_claim(filter, doc! {
            "$set": { "phase": phase, "updated_at": DateTime::now() },
            "$push": { "events": { "$each": [mongodb::bson::serialize_to_bson(&event)
                .map_err(|error| StoreError::Malformed(error.to_string()))?], "$slice": -MAX_EVENTS } },
        }).await?;
        // A replayed gate is harmless, but a lost lease must stop the worker.
        if !applied {
            self.write(lease, doc! { "$set": { "updated_at": DateTime::now() } })
                .await?;
        }
        Ok(())
    }

    /// A leased worker records each observed phase transition once. Deriving
    /// the next sequence from retained events also supports operations admitted
    /// by older workers, whose four fixed event numbers had different timing.
    pub(crate) async fn record_progress(
        &self,
        lease: &LifecycleLease,
        phase: &str,
        status: &str,
        message: &str,
    ) -> Result<(), StoreError> {
        self.record_progress_many(lease, &[(phase, status, message)])
            .await
    }

    pub(crate) async fn parent_ready_budget(
        &self,
        lease: &LifecycleLease,
    ) -> Result<Duration, StoreError> {
        const BUDGET_MS: i64 = 600_000;
        let deadline = doc! { "$cond": [
            { "$eq": [{ "$type": "$parent_ready_deadline_at" }, "missing"] },
            { "$add": ["$$NOW", BUDGET_MS] },
            "$parent_ready_deadline_at",
        ] };
        let update = vec![doc! { "$set": { "parent_ready_deadline_at": deadline } }];
        let row = self
            .operations
            .clone_with_type::<Document>()
            .find_one_and_update(lease.filter(), update)
            .return_document(ReturnDocument::After)
            .projection(doc! { "_id": 0, "parent_ready_deadline_at": 1, "authority_now": "$$NOW" })
            .await
            .map_err(driver)?
            .ok_or(LOST_CLAIM)?;
        let [Ok(deadline), Ok(now)] = ["parent_ready_deadline_at", "authority_now"]
            .map(|field| row.get_datetime(field).map(|date| date.timestamp_millis()))
        else {
            return Err(StoreError::Malformed(
                "invalid parent readiness deadline".into(),
            ));
        };
        Ok(Duration::from_millis(
            deadline.saturating_sub(now).clamp(0, BUDGET_MS) as u64,
        ))
    }

    pub(crate) async fn record_progress_many(
        &self,
        lease: &LifecycleLease,
        observations: &[(&str, &str, &str)],
    ) -> Result<(), StoreError> {
        if observations.is_empty() || observations.len() > 2 {
            return Err(StoreError::Malformed(
                "lifecycle progress requires one or two adjacent observations".into(),
            ));
        }
        let current = self
            .operations
            .find_one(lease.filter())
            .await
            .map_err(driver)?
            .ok_or(LOST_CLAIM)?;
        let mut sequence = current
            .events
            .iter()
            .map(|event| event.sequence)
            .max()
            .unwrap_or(0);
        let mut appended: Vec<LifecycleEvent> = Vec::with_capacity(observations.len());
        for &(phase, status, message) in observations {
            if current.events.iter().chain(&appended).any(|event| {
                event.phase == phase && (event.status == status || event.status == "ready")
            }) {
                continue;
            }
            sequence = sequence
                .checked_add(1)
                .filter(|sequence| *sequence <= i64::MAX as u64)
                .ok_or_else(|| {
                    StoreError::Malformed("lifecycle event sequence exhausted".into())
                })?;
            appended.push(LifecycleEvent {
                sequence,
                phase: phase.into(),
                status: status.into(),
                message: message.into(),
                occurred_at: now_rfc3339(),
            });
        }
        let Some(last) = appended.last() else {
            return Ok(());
        };
        // Recheck lease expiry after the read. The event CAS protects all
        // observations if another writer changes history under the same token.
        let mut filter = lease.filter();
        filter.insert(
            "events",
            mongodb::bson::serialize_to_bson(&current.events)
                .map_err(|error| StoreError::Malformed(error.to_string()))?,
        );
        let events = mongodb::bson::serialize_to_bson(&appended)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let update = doc! {
            "$set": { "phase": &last.phase, "updated_at": DateTime::now() },
            "$push": { "events": { "$each": events, "$slice": -MAX_EVENTS } },
        };
        self.write_matching(filter, update).await
    }

    pub(crate) async fn mark_sandbox(
        &self,
        lease: &LifecycleLease,
        sandbox_id: &str,
    ) -> Result<(), StoreError> {
        // Ordinary operations can bind once. Canary admission has already
        // bound its Sandbox, so either kind can only repeat an existing ID.
        let mut filter = lease.filter();
        filter.insert("sandbox_id", doc! { "$not": { "$type": "array" } });
        filter.insert(
            "$or",
            [
                doc! { "sandbox_id": sandbox_id },
                doc! { "canary_admission": { "$exists": false }, "sandbox_id": Bson::Null },
            ],
        );
        let update = doc! { "$set": {
            "sandbox_id": sandbox_id, "updated_at": DateTime::now(),
            "shard_id": i32::from(layer2_core::operation_keys::sandbox_shard_id(sandbox_id)),
        } };
        self.write_matching(filter, update).await
    }

    /// Record the immutable public source and its credential-free mode together.
    pub(crate) async fn pin_public_repository(
        &self,
        lease: &LifecycleLease,
        pin: &super::PublicRepositoryPin,
    ) -> Result<(), StoreError> {
        let mut filter = lease.filter();
        filter.insert("sandbox_id", Bson::Null);
        filter.insert("repository_commit", Bson::Null);
        filter.insert(
            "input.behavior",
            doc! {"$in": ["repository_choice", "public_repository"]},
        );
        filter.insert("repository_access_pin", Bson::Null);
        let pin = doc! {"url": &pin.url, "commit": &pin.commit};
        filter.insert(
            "public_repository",
            doc! { "$in": [Bson::Null, Bson::Document(pin.clone())] },
        );
        let update = doc! { "$set": {"public_repository": pin, "updated_at": DateTime::now()} };
        self.write_matching(filter, update).await
    }

    /// Pin the original probe result before allocating or building profiles.
    pub(crate) async fn pin_repository_commit(
        &self,
        lease: &LifecycleLease,
        commit: &str,
    ) -> Result<(), StoreError> {
        let mut filter = lease.filter();
        filter.insert("sandbox_id", Bson::Null);
        filter.insert(
            "repository_commit",
            doc! { "$in": [Bson::Null, Bson::String(commit.into())] },
        );
        let update =
            doc! { "$set": { "repository_commit": commit, "updated_at": DateTime::now() } };
        self.write_matching(filter, update).await
    }

    pub(crate) async fn pin_repository_access(
        &self,
        lease: &LifecycleLease,
        pin: &super::RepositoryAccessPin,
    ) -> Result<(), StoreError> {
        let value = mongodb::bson::serialize_to_bson(pin)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let mut filter = lease.filter();
        filter.insert("owner", &pin.owner);
        filter.insert("sandbox_id", Bson::Null);
        filter.insert("public_repository", Bson::Null);
        filter.insert(
            "repository_access_pin",
            doc! { "$in": [Bson::Null, value.clone()] },
        );
        filter.insert(
            "repository_commit",
            doc! { "$in": [Bson::Null, Bson::String(pin.commit.clone())] },
        );
        let update = doc! { "$set": {
            "repository_access_pin": value,
            "repository_commit": &pin.commit,
            "updated_at": DateTime::now(),
        } };
        self.write_matching(filter, update).await
    }

    pub(crate) async fn mark_agent(
        &self,
        lease: &LifecycleLease,
        agent_id: &str,
    ) -> Result<(), StoreError> {
        self.write(
            lease,
            doc! { "$set": { "agent_id": agent_id, "updated_at": DateTime::now() } },
        )
        .await
    }

    pub(crate) async fn succeed(
        &self,
        lease: &LifecycleLease,
        agent_id: &str,
    ) -> Result<(), StoreError> {
        let receipt = super::super::creation_outcomes::TerminalReceipt::from_outcome(
            &lease.id,
            Some(agent_id),
            None,
            None,
            None,
        )?
        .into_bson()?;
        self.finish_claim(
            lease,
            doc! { "$set": { "status": "succeeded", "phase": "agent_startup",
            "agent_id": agent_id, "terminal_receipt": receipt,
            "lease_token": Bson::Null, "lease_expires_at": Bson::Null, "connection": Bson::Null,
            "updated_at": DateTime::now() },
            "$unset": { "op_lease.holder": "", "op_lease.member_bound": "" } },
        )
        .await
    }

    pub(crate) async fn wait_for_connection(
        &self,
        lease: &LifecycleLease,
        services: Vec<String>,
        target: serde_json::Value,
        repository_access: Option<layer1_public::rest::RepositoryAccessRefusal>,
    ) -> Result<(), StoreError> {
        self.write_connection_wait(
            lease,
            AgentLifecycleConnectionRequired {
                services,
                target,
                repository_access,
                repository_scope_repair: None,
            },
        )
        .await
    }

    pub(crate) async fn wait_for_repository_access(
        &self,
        lease: &LifecycleLease,
        target: serde_json::Value,
        reason: layer1_public::rest::RepositoryAccessRefusal,
        repair: Option<layer1_public::rest::RepositoryScopeRepair>,
    ) -> Result<(), StoreError> {
        self.write_connection_wait(
            lease,
            AgentLifecycleConnectionRequired {
                services: vec![crate::trigger::GITHUB_SERVICE.into()],
                target,
                repository_access: Some(reason),
                repository_scope_repair: repair,
            },
        )
        .await
    }

    async fn write_connection_wait(
        &self,
        lease: &LifecycleLease,
        connection: AgentLifecycleConnectionRequired,
    ) -> Result<(), StoreError> {
        let value = mongodb::bson::serialize_to_bson(&connection)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        self.write(
            lease,
            vec![doc! { "$set": { "status": "waiting_for_connection",
                "connection": { "$literal": value }, "lease_token": Bson::Null,
                "lease_expires_at": Bson::Null, "updated_at": "$$NOW",
                "op_lease.holder": Bson::Null, "op_lease.member_bound": Bson::Null,
                "retry_at": { "$add": ["$$NOW", 30_000_i64] },
            } }],
        )
        .await
    }

    pub(crate) async fn fail_with_metadata(
        &self,
        lease: &LifecycleLease,
        error: &str,
        failure: Option<layer1_public::rest::AgentLifecycleFailure>,
        code: layer1_public::rest::creation_outcomes::RefusalCode,
    ) -> Result<(), StoreError> {
        let update =
            super::super::creation_outcomes::failure_update(&lease.id, error, failure, code)?;
        self.finish_claim(lease, update).await
    }
}
