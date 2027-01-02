use super::*;
use cma_usage::measured_delivery_storage::{self, MeasuredDeliveryError};

impl CaptureStore {
    // formal: core — Use the existing measured inventory handle, namespace and caller cursor. | measured_delivery_plan::delivery_cursor | measured_delivery_plan::measured_delivery_fields
    pub(in crate::store::sandbox_usage_export) async fn measured_delivery_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        measured_delivery_storage::measured_delivery_page(
            &self.collection(INVENTORY),
            &self.config.namespace,
            after,
        )
        .await
        .map_err(|error| match error {
            MeasuredDeliveryError::Unavailable => unavailable("measured delivery lookup unavailable"),
            MeasuredDeliveryError::Corrupt => corrupt(),
            MeasuredDeliveryError::Key(error) => keys::key_error(error),
            MeasuredDeliveryError::Record(error) => record_error(error),
        })
    }
}
