//! Deployment-wide request budgets, serialized by MongoDB and its clock.
use cma_usage::{
    request_budget_charge::RequestBudgetMode,
    request_budget_store::{charge_requests, COLLECTION as REQUEST_LIMITS_COLLECTION},
};
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    error::{ErrorKind, WriteFailure},
    options::IndexOptions,
    Collection, Database, IndexModel,
};
use std::time::Duration;

pub(crate) const COLLECTION: &str = REQUEST_LIMITS_COLLECTION;

pub(crate) struct MongoRequestLimits {
    limits: Collection<Document>,
    #[cfg(test)]
    test_clock_millis: Option<i64>,
}

impl MongoRequestLimits {
    #[cfg(test)]
    pub(crate) async fn open(database: &Database) -> Result<Self, StoreError> {
        Self::prepare_schema(database).await?;
        Ok(Self::handles(database))
    }

    // formal: blocked — Use the existing MongoDB schema plan and TTL index for the Usage request budget. | independent_replicas_share_one_budget_and_restart_retains_it
    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        super::schema::ensure_collections(database, &[COLLECTION]).await?;
        let rows: mongodb::Collection<Document> =
            crate::store::durability::majority_collection(database, COLLECTION);
        crate::store::schema::startup_indexes(
            &rows,
            [IndexModel::builder()
                .keys(doc! { "expires_at": 1 })
                .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                .build()],
        )
        .await
        .map_err(unavailable)
    }

    // formal: blocked — Bind the existing request budget MongoDB collection with majority concern. | independent_replicas_share_one_budget_and_restart_retains_it
    pub(super) fn handles(database: &Database) -> Self {
        let limits = crate::store::durability::majority_collection(database, COLLECTION);
        Self {
            limits,
            #[cfg(test)]
            test_clock_millis: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_clock_millis(&mut self, millis: i64) {
        self.test_clock_millis = Some(millis);
    }

    // formal: blocked — Supply one token to the proved request budget plan and MongoDB charge. | independent_replicas_share_one_budget_and_restart_retains_it
    pub(crate) async fn check(
        &self,
        key: &str,
        per_minute: u32,
    ) -> Result<Option<u64>, StoreError> {
        self.charge(key, per_minute, 1).await
    }

    // formal: blocked — Supply the minute tier to the Usage request_budget_mode and MongoDB charge. | independent_replicas_share_one_budget_and_restart_retains_it
    pub(crate) async fn charge(
        &self,
        key: &str,
        per_minute: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        charge_requests(
            &self.limits,
            key,
            RequestBudgetMode::Minute,
            per_minute,
            tokens,
            self.clock_override(),
            unavailable,
        )
        .await
    }

    // formal: blocked — Supply the prepaid tier and original collection to the Usage request_budget_write receipt and readback. | independent_replicas_share_one_budget_and_restart_retains_it
    pub(crate) async fn charge_prepaid(
        &self,
        key: &str,
        per_minute: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        charge_requests(
            &self.limits,
            key,
            RequestBudgetMode::Prepaid,
            per_minute,
            tokens,
            self.clock_override(),
            unavailable,
        )
        .await
    }

    // formal: blocked — Supply the original independently configured rate and burst to the Usage rule and MongoDB charge. | lifecycle_burst_one_is_shared_and_stop_delete_refill_independently
    pub(crate) async fn charge_with_burst(
        &self,
        key: &str,
        per_minute: u32,
        burst: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        charge_requests(
            &self.limits,
            key,
            RequestBudgetMode::Lifecycle { burst },
            per_minute,
            tokens,
            self.clock_override(),
            unavailable,
        )
        .await
    }

    // formal: no decision — Forward the synthetic test clock when the fixture exposes it.
    fn clock_override(&self) -> Option<i64> {
        #[cfg(test)]
        {
            self.test_clock_millis
        }
        #[cfg(not(test))]
        {
            None
        }
    }
}

// formal: blocked — Redact the native MongoDB driver error kind using the existing diagnostic tags. | request_budget_failure_keeps_timeout_class_but_redacts_driver_details
fn unavailable(error: mongodb::error::Error) -> StoreError {
    let code = super::member_write_diagnostics::driver_code(&error);
    let reason = match error.kind.as_ref() {
        ErrorKind::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => "io_timeout",
        ErrorKind::Io(_) => "io",
        ErrorKind::ServerSelection { .. } => "server_selection",
        ErrorKind::ConnectionPoolCleared { .. } => "connection_pool_cleared",
        ErrorKind::Write(WriteFailure::WriteConcernError(_)) => "write_concern",
        _ if code == Some(112) => "write_conflict",
        ErrorKind::Write(_) => "write",
        ErrorKind::Command(_) => "command",
        _ => "driver",
    };
    tracing::warn!(
        reason,
        mongo_code = code,
        "shared request budget unavailable"
    );
    StoreError::Unavailable(format!("request budget: {reason}"))
}

#[cfg(test)]
#[path = "request_limits_tests.rs"]
mod tests;
