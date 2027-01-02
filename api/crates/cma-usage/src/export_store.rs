//! Existing allocated and completeness custody operations for the Usage worker.

use crate::{
    allocated_delivery::{DeliveryAttempt, DeliveryOutcome},
    completeness_delivery_storage::{CompletenessAttempt, CompletenessResult},
};

#[async_trait::async_trait]
pub trait UsageExportStore: Send + Sync + 'static {
    type Error: std::fmt::Display + Send;

    fn namespace(&self) -> &str;
    fn completeness_enabled(&self) -> bool;
    fn completeness_conflict() -> Self::Error;

    async fn producer_blocked(&self, destination: &str) -> Result<bool, Self::Error>;
    async fn export_streams(&self, after: &str) -> Result<Vec<String>, Self::Error>;
    async fn claim_delivery(
        &self,
        stream: &str,
        destination: &str,
    ) -> Result<Option<DeliveryAttempt>, Self::Error>;
    async fn finish_delivery(
        &self,
        attempt: &DeliveryAttempt,
        outcome: DeliveryOutcome,
    ) -> Result<bool, Self::Error>;
    async fn event_digest(
        &self,
        stream: &str,
        sequence: u64,
    ) -> Result<Option<String>, Self::Error>;

    async fn completeness_source_page(&self, after: &str) -> Result<Vec<String>, Self::Error>;
    async fn backfill_completeness(&self, stream: &str) -> Result<bool, Self::Error>;
    async fn rebuild_measured_completeness(&self) -> Result<(), Self::Error>;
    async fn completeness_delivery_page(&self, after: &str) -> Result<Vec<String>, Self::Error>;
    async fn claim_completeness(
        &self,
        id: &str,
        destination: &str,
    ) -> Result<Option<CompletenessAttempt>, Self::Error>;
    async fn finish_completeness(
        &self,
        attempt: &CompletenessAttempt,
        result: CompletenessResult,
    ) -> Result<(), Self::Error>;
}
