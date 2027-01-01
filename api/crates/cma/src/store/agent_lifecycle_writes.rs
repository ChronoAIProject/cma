//! Every worker mutation is conditional on its current, unexpired claim.
use super::super::creation_outcomes::{
    failure_update,
    publication::{claim_fence, live_claim},
    write_claimed_outcome, TerminalReceipt,
};
use super::*;
use cma_core_store::agent_lifecycle_operations::writes::{
    rules::claimed_write, success_update, AccessPin, ClaimedOperation,
};
use mongodb::bson::Document;

impl LifecycleLease {
    // formal: core — Read the numeric fence of this lease token. | store::creation_outcomes::publication::claim_rules::claim_fence
    pub(crate) fn diagnostic_fence(&self) -> Option<u64> {
        claim_fence(&self.token)
    }

    pub(in crate::store) fn filter(&self) -> Document {
        live_claim(&self.id, &self.token)
    }
}

impl MongoAgentLifecycleStore {
    fn claimed(&self, lease: &LifecycleLease) -> ClaimedOperation<'_, LifecycleRecord> {
        ClaimedOperation {
            operations: &self.operations,
            fields: LifecycleRecord::fields,
            live: lease.filter(),
        }
    }

    async fn finish_claim(
        &self,
        lease: &LifecycleLease,
        update: Document,
    ) -> Result<(), StoreError> {
        let applied = write_claimed_outcome(
            &self.operations.clone_with_type(),
            self.operations.client(),
            &lease.id,
            &lease.token,
            update,
        )
        .await?;
        claimed_write(u64::from(applied))
    }

    /// Preserve all immutable input and admitted child IDs across transient
    /// dependency failures. Backoff is durable, bounded and claim-fenced.
    pub(crate) async fn retry(
        &self,
        lease: &LifecycleLease,
        attempts: u32,
    ) -> Result<(), StoreError> {
        let retried = self.claimed(lease).retry(attempts).await;
        retried.map_err(store_error)
    }

    pub(crate) async fn retry_sandbox_quota(
        &self,
        lease: &LifecycleLease,
        prior_refusals: Option<u32>,
    ) -> Result<bool, StoreError> {
        self.claimed(lease)
            .retry_sandbox_quota(prior_refusals)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn renew(&self, lease: &LifecycleLease) -> Result<(), StoreError> {
        self.claimed(lease).renew().await.map_err(store_error)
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
        let event = mongodb::bson::serialize_to_bson(&event)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let mut filter = lease.filter();
        filter.insert("events.sequence", doc! { "$ne": sequence as i64 });
        let update = doc! {
            "$set": { "phase": phase, "updated_at": DateTime::now() },
            "$push": { "events": { "$each": [event], "$slice": -MAX_EVENTS } },
        };
        let applied = self.operations.update_one(filter, update).await;
        if applied.map_err(driver)?.matched_count == 1 {
            return Ok(());
        }
        // A replayed gate is harmless, but a lost lease must stop the worker.
        let touched = doc! { "$set": { "updated_at": DateTime::now() } };
        let touched = self.operations.update_one(lease.filter(), touched).await;
        claimed_write(touched.map_err(driver)?.matched_count)
    }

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
        let left = self.claimed(lease).parent_ready_budget().await;
        left.map_err(store_error)
    }

    pub(crate) async fn record_progress_many(
        &self,
        lease: &LifecycleLease,
        observations: &[(&str, &str, &str)],
    ) -> Result<(), StoreError> {
        let recorded = self.claimed(lease).record_progress(observations).await;
        recorded.map_err(store_error)
    }

    pub(crate) async fn mark_sandbox(
        &self,
        lease: &LifecycleLease,
        sandbox_id: &str,
    ) -> Result<(), StoreError> {
        let marked = self.claimed(lease).mark_sandbox(sandbox_id).await;
        marked.map_err(store_error)
    }

    /// Record the immutable public source and its credential-free mode together.
    pub(crate) async fn pin_public_repository(
        &self,
        lease: &LifecycleLease,
        pin: &super::PublicRepositoryPin,
    ) -> Result<(), StoreError> {
        self.claimed(lease)
            .pin_public_repository(&pin.url, &pin.commit)
            .await
            .map_err(store_error)
    }

    /// Pin the original probe result before allocating or building profiles.
    pub(crate) async fn pin_repository_commit(
        &self,
        lease: &LifecycleLease,
        commit: &str,
    ) -> Result<(), StoreError> {
        let pinned = self.claimed(lease).pin_repository_commit(commit).await;
        pinned.map_err(store_error)
    }

    pub(crate) async fn pin_repository_access(
        &self,
        lease: &LifecycleLease,
        pin: &super::RepositoryAccessPin,
    ) -> Result<(), StoreError> {
        let access = AccessPin {
            owner: &pin.owner,
            commit: &pin.commit,
            value: stored(pin)?,
        };
        let pinned = self.claimed(lease).pin_repository_access(access).await;
        pinned.map_err(store_error)
    }

    pub(crate) async fn mark_agent(
        &self,
        lease: &LifecycleLease,
        agent_id: &str,
    ) -> Result<(), StoreError> {
        let marked = self.claimed(lease).mark_agent(agent_id).await;
        marked.map_err(store_error)
    }

    pub(crate) async fn succeed(
        &self,
        lease: &LifecycleLease,
        agent_id: &str,
    ) -> Result<(), StoreError> {
        let receipt = TerminalReceipt::from_outcome(&lease.id, Some(agent_id), None, None, None)?;
        self.finish_claim(lease, success_update(agent_id, receipt.into_bson()?))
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
        self.claimed(lease)
            .wait_for_connection(stored(&connection)?)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn fail_with_metadata(
        &self,
        lease: &LifecycleLease,
        error: &str,
        failure: Option<layer1_public::rest::AgentLifecycleFailure>,
        code: layer1_public::rest::creation_outcomes::RefusalCode,
    ) -> Result<(), StoreError> {
        let update = failure_update(&lease.id, error, failure, code)?;
        self.finish_claim(lease, update).await
    }
}

fn stored(value: &impl Serialize) -> Result<Bson, StoreError> {
    mongodb::bson::serialize_to_bson(value)
        .map_err(|error| StoreError::Malformed(error.to_string()))
}
