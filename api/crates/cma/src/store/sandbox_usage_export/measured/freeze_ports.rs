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

pub(crate) trait FreezeMeasuredInput {
    fn freeze(
        self,
        series: Vec<PhysicalSeries>,
        complete: bool,
    ) -> Result<MeasuredPublication, SandboxStoreError>;
}

// formal: core — Pass the live preparation and binding segment callback to the Usage refresh decision. | cma_usage::measured_replay_rules::measured_replay_metrics
fn refresh_hold(
    input: &MeasuredInput,
    frozen: Option<&FrozenMeasuredMinute>,
    complete: bool,
) -> Result<Option<String>, SandboxStoreError> {
    measured_refresh_hold(
        MeasuredRefreshInput {
            stream: &input.stream,
            minute: input.minute,
            predecessor: input.predecessor.as_ref(),
            previous: input.previous_evidence.as_ref(),
            bindings: &input.bindings,
            frozen,
            complete,
        },
        || input.binding_segments(),
    )
    .map_err(|error| match error {
        MeasuredReplayReadError::Driver(error) => unavailable(error),
        MeasuredReplayReadError::Corrupt => corrupt(),
    })
}

impl FreezeMeasuredInput for MeasuredInput {
    // formal: core — Supply the original source and replay decisions to the Usage freeze. | cma_usage::measured_freeze_rules::measured_freeze_hold
    fn freeze(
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
            refresh_hold,
        )
        .map_err(|error| match error {
            MeasuredFreezeError::InvalidInput => unavailable("invalid measured input"),
            MeasuredFreezeError::ManifestBound => unavailable("measured manifest bound"),
            MeasuredFreezeError::Corrupt => corrupt(),
            MeasuredFreezeError::Refresh(error) => error,
        })
    }
}
