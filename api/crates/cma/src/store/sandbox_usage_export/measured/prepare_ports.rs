use super::{corrupt, unavailable, CaptureStore, MeasuredLease, SandboxStoreError};
use cma_usage::measured_prepare::{self, MeasuredPrepareError};

pub(crate) use cma_usage::measured_prepare::MeasuredInput;

impl CaptureStore {
    // formal: core — Use the original capture store and translate the three retained error categories. | cma_usage::measured_prepare_rules::measured_prepare_minute
    pub(crate) async fn prepare_measured(
        &self,
        lease: &MeasuredLease,
    ) -> Result<Option<MeasuredInput>, SandboxStoreError> {
        measured_prepare::prepare_measured(self, lease)
            .await
            .map_err(|error| match error {
                MeasuredPrepareError::Unavailable => unavailable("measured snapshot unavailable"),
                MeasuredPrepareError::Corrupt => corrupt(),
                MeasuredPrepareError::AllocatedRecord => super::super::corrupt(),
            })
    }
}
