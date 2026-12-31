use super::{corrupt, unavailable, MeasuredInput, SandboxStoreError};
use layer3_adapter::sandbox_metrics::PhysicalSeries;
use cma_usage::measured_freeze::{
    freeze_measured_publication, MeasuredFreezeError, MeasuredFreezeSource, MeasuredManifest,
};

pub(super) type Manifest = MeasuredManifest<MeasuredInput>;
pub(crate) type MeasuredPublication =
    cma_usage::measured_freeze::MeasuredPublication<MeasuredInput>;

impl MeasuredInput {
    pub(crate) fn freeze(
        self,
        series: Vec<PhysicalSeries>,
        complete: bool,
    ) -> Result<MeasuredPublication, SandboxStoreError> {
        freeze_measured_publication(
            self,
            series,
            complete,
            |input| MeasuredFreezeSource {
                stream: &input.stream,
                minute: input.minute,
                expected: &input.expected,
                bindings: input.bindings(),
                resource: &input.resource,
                hold: input.hold.as_deref(),
                predecessor: input.predecessor.as_ref(),
            },
            MeasuredInput::refresh_hold,
        )
        .map_err(|error| match error {
            MeasuredFreezeError::InvalidInput => unavailable("invalid measured input"),
            MeasuredFreezeError::ManifestBound => unavailable("measured manifest bound"),
            MeasuredFreezeError::Corrupt => corrupt(),
            MeasuredFreezeError::Refresh(error) => error,
        })
    }
}
