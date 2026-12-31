use super::*;
use cma_usage::{
    measured_replay::{
        invalidates_measured_bindings, read_previous_measured_evidence, retains_measured_physical,
        retains_measured_samples, MeasuredReplayInput, MeasuredReplayReadError,
    },
    measured_replay_rules::{
        measured_refresh_metric, measured_refresh_stage, measured_replay_decimal,
        MeasuredRefreshMetric, MeasuredRefreshStage,
    },
};
use layer2_core::{sandbox_metrics::Range, sandbox_usage_evidence::FrozenMeasuredMinute};

pub(super) use cma_usage::measured_replay::PreviousMeasuredEvidence as PreviousEvidence;

impl CaptureStore {
    pub(super) async fn previous_measured_evidence(
        &self,
        stream: &MeasuredStream,
        minute: u64,
        head: &FactHead,
        session: &mut ClientSession,
    ) -> Result<PreviousEvidence, SandboxStoreError> {
        read_previous_measured_evidence(
            self,
            session,
            stream,
            minute,
            head,
            |input: &MeasuredInput| MeasuredReplayInput {
                minute: input.minute,
                stream: &input.stream,
                resource: &input.resource,
                bindings: &input.bindings,
            },
            MeasuredInput::binding_segments,
        )
        .await
        .map_err(|error| match error {
            MeasuredReplayReadError::Driver(error) => unavailable(error),
            MeasuredReplayReadError::Corrupt => corrupt(),
        })
    }
}

impl MeasuredInput {
    pub(super) fn refresh_hold(
        &self,
        frozen: Option<&FrozenMeasuredMinute>,
        complete: bool,
    ) -> Result<Option<String>, SandboxStoreError> {
        let (previous, frozen) = match measured_refresh_stage(
            self.predecessor.as_ref(),
            self.previous_evidence.as_ref(),
            complete,
            frozen,
        ) {
            MeasuredRefreshStage::Initial => return Ok(None),
            MeasuredRefreshStage::Corrupt => return Err(corrupt()),
            MeasuredRefreshStage::Unavailable => {
                return Ok(Some("refresh_source_unavailable".into()))
            }
            MeasuredRefreshStage::Compare { previous, frozen } => (previous, frozen),
        };
        let observations = frozen.observed_support().map_err(|_| corrupt())?;
        let current = frozen.fact();
        let current_support = self.binding_segments();
        for (index, (old, new)) in previous
            .fact
            .metrics
            .iter()
            .zip(&current.metrics)
            .enumerate()
        {
            let old_coverage =
                measured_replay_decimal(old.covered_binding_ms.as_bytes()).ok_or_else(corrupt)?;
            let new_coverage =
                measured_replay_decimal(new.covered_binding_ms.as_bytes()).ok_or_else(corrupt)?;
            let reduced = match measured_refresh_metric(
                old_coverage,
                new_coverage,
                old.quantity.as_deref(),
                new.quantity.as_deref(),
            ) {
                MeasuredRefreshMetric::Retained => false,
                MeasuredRefreshMetric::RequireInvalidation => true,
                MeasuredRefreshMetric::CheckSupport => {
                    let window = Range {
                        from: self.minute,
                        to: self.minute + 60,
                    };
                    !retains_measured_physical(
                        &previous.support,
                        &current_support,
                        &self.stream,
                        window,
                        index,
                    ) || !retains_measured_samples(
                        previous,
                        &current_support,
                        &observations,
                        window,
                        index,
                    )
                }
            };
            if reduced
                && !invalidates_measured_bindings(
                    &previous.bindings,
                    &self.bindings,
                    &self.stream,
                    index,
                )
            {
                return Ok(Some("refresh_evidence_incomplete".into()));
            }
        }
        Ok(None)
    }
}
