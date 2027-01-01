//! The application supplies the existing CaptureStore to the Usage worker.

use crate::{
    config::UsageExportConfig,
    store::{sandbox_usage_export::CaptureStore, MongoSandboxStore},
};
use cma_usage::{
    allocated_delivery::{DeliveryAttempt, DeliveryOutcome},
    completeness_delivery_storage::{CompletenessAttempt, CompletenessResult},
    export_store::UsageExportStore,
    export_transport::UsageTransport,
    export_worker,
};
use layer2_core::sandbox::store::SandboxStoreError;
use std::sync::Arc;

use super::nyxid;

pub(crate) type UsageExporter = export_worker::UsageExporter<CaptureStore>;

// formal: blocked — Use the current capture handle and pass its actual namespace to the proved export_namespace_matches check. | an_owner_retry_does_not_starve_other_streams_and_export_off_performs_no_io
pub(crate) fn configured_exporter(
    store: &MongoSandboxStore,
    config: Option<&UsageExportConfig>,
) -> Result<Option<UsageExporter>, String> {
    config
        .map(|config| {
            let capture = store.usage_capture_store().ok_or("usage export requires capture")?;
            new_exporter(capture, config)
        })
        .transpose()
}

// formal: blocked — Prepare the configured provider only after the Usage namespace check admits it. | token_rotation_and_transport_restart_keep_exact_frozen_bytes_and_usage_scopes
pub(crate) fn new_exporter(
    store: CaptureStore,
    config: &UsageExportConfig,
) -> Result<UsageExporter, String> {
    UsageExporter::new(store, &config.namespace, || {
        let transport: Arc<dyn UsageTransport> = Arc::new(nyxid::from_config(config)?);
        Ok((transport, config.destination()))
    })
}

#[async_trait::async_trait]
impl UsageExportStore for CaptureStore {
    type Error = SandboxStoreError;

    // formal: no decision — Use the original application field or error alias.
    fn namespace(&self) -> &str {
        CaptureStore::namespace(self)
    }

    // formal: no decision — Use the original application field or error alias.
    fn completeness_enabled(&self) -> bool {
        CaptureStore::completeness_enabled(self)
    }

    // formal: no decision — Use the original application field or error alias.
    fn completeness_conflict() -> Self::Error {
        SandboxStoreError::Conflict
    }

    // formal: blocked — Bind the producer through the existing MongoDB custody operation. | lost_reply_after_majority_receipt_recovers_after_restart_without_second_submit
    async fn producer_blocked(&self, destination: &str) -> Result<bool, Self::Error> {
        CaptureStore::producer_blocked(self, destination).await
    }

    // formal: blocked — Read the existing MongoDB source page for the actual cursor. | lost_reply_after_majority_receipt_recovers_after_restart_without_second_submit
    async fn export_streams(&self, after: &str) -> Result<Vec<String>, Self::Error> {
        CaptureStore::export_streams(self, after).await
    }

    // formal: blocked — Pass the exact stream and destination to the existing guarded MongoDB claim. | lost_reply_after_majority_receipt_recovers_after_restart_without_second_submit
    async fn claim_delivery(
        &self,
        stream: &str,
        destination: &str,
    ) -> Result<Option<DeliveryAttempt>, Self::Error> {
        CaptureStore::claim_delivery(self, stream, destination).await
    }

    // formal: blocked — Pass the actual Usage finish plan and claim to the existing MongoDB fence. | lost_reply_after_majority_receipt_recovers_after_restart_without_second_submit
    async fn finish_delivery(
        &self,
        attempt: &DeliveryAttempt,
        outcome: DeliveryOutcome,
    ) -> Result<bool, Self::Error> {
        CaptureStore::finish_delivery(self, attempt, outcome).await
    }

    // formal: blocked — Load the actual retained digest from MongoDB for the proved check_cursor_digest rule. | changed_cursor_retries_retained_custody_and_wrong_validated_head_still_holds
    async fn event_digest(
        &self,
        stream: &str,
        sequence: u64,
    ) -> Result<Option<String>, Self::Error> {
        CaptureStore::event_digest(self, stream, sequence).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn completeness_source_page(&self, after: &str) -> Result<Vec<String>, Self::Error> {
        CaptureStore::completeness_source_page(self, after).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn backfill_completeness(&self, stream: &str) -> Result<bool, Self::Error> {
        CaptureStore::backfill_completeness(self, stream).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn rebuild_measured_completeness(&self) -> Result<(), Self::Error> {
        CaptureStore::rebuild_measured_completeness(self).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn completeness_delivery_page(&self, after: &str) -> Result<Vec<String>, Self::Error> {
        CaptureStore::completeness_delivery_page(self, after).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn claim_completeness(
        &self,
        id: &str,
        destination: &str,
    ) -> Result<Option<CompletenessAttempt>, Self::Error> {
        CaptureStore::claim_completeness(self, id, destination).await
    }

    // formal: blocked — Dispatch the original async MongoDB completeness operation and return its unchanged outcome. | completeness_pending_fragment_survives_progress_and_retry_after_restart
    async fn finish_completeness(
        &self,
        attempt: &CompletenessAttempt,
        result: CompletenessResult,
    ) -> Result<(), Self::Error> {
        CaptureStore::finish_completeness(self, attempt, result).await
    }
}
