use super::{corrupt, unavailable, MeasuredInput, SandboxStoreError};
use cma_usage::measured_freeze::{
    freeze_measured_publication, MeasuredFreezeError, MeasuredFreezeSource, MeasuredManifest,
};
use cma_usage::measured_replay::{
    measured_refresh_hold, MeasuredRefreshInput, MeasuredReplayReadError,
};
use layer2_core::sandbox_usage_evidence::FrozenMeasuredMinute;
use layer3_adapter::sandbox_metrics::PhysicalSeries;

pub(super) type Manifest = MeasuredManifest<MeasuredInput>;
pub(crate) type MeasuredPublication =
    cma_usage::measured_freeze::MeasuredPublication<MeasuredInput>;

impl MeasuredInput {
    // formal: core — Pass the live preparation and binding segment callback to the Usage refresh decision. | cma_usage::measured_replay_rules::measured_replay_metrics
    fn refresh_hold(
        &self,
        frozen: Option<&FrozenMeasuredMinute>,
        complete: bool,
    ) -> Result<Option<String>, SandboxStoreError> {
        measured_refresh_hold(
            MeasuredRefreshInput {
                stream: &self.stream,
                minute: self.minute,
                predecessor: self.predecessor.as_ref(),
                previous: self.previous_evidence.as_ref(),
                bindings: &self.bindings,
                frozen,
                complete,
            },
            || self.binding_segments(),
        )
        .map_err(|error| match error {
            MeasuredReplayReadError::Driver(error) => unavailable(error),
            MeasuredReplayReadError::Corrupt => corrupt(),
        })
    }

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
