use super::*;
use cma_usage::{
    measured_replay::{
        invalidates_measured_bindings, read_previous_measured_evidence, retains_measured_support,
        MeasuredReplayInput, MeasuredReplayReadError,
    },
    measured_replay_rules::{
        measured_refresh_metric, measured_refresh_stage, measured_replay_decimal, replay_covers,
        replay_first_segment, replay_sample_key, MeasuredRefreshMetric, MeasuredRefreshStage,
        MeasuredReplaySegment, MeasuredReplayWitness,
    },
};
use layer2_core::{
    sandbox_metrics::{Binding, BindingKind, ProofStatus, Range},
    sandbox_usage_evidence::{FrozenMeasuredMinute, ObservedSupport},
};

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
                    !self.retains_support(previous, &current_support, index)
                        || !retains_samples(previous, &current_support, &observations, index)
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

    fn retains_support(
        &self,
        previous: &PreviousEvidence,
        current: &[(String, Binding)],
        metric: usize,
    ) -> bool {
        let kind = if metric == 2 {
            BindingKind::Home
        } else {
            BindingKind::Compute
        };
        let minute = Range {
            from: self.minute,
            to: self.minute + 60,
        };
        previous
            .support
            .iter()
            .filter(|(_, binding)| {
                binding.kind == kind
                    && binding.proof_status == ProofStatus::Verified
                    && binding.sandbox_id == self.stream.sandbox_id
                    && binding.owner_subject == self.stream.owner
            })
            .all(|(id, old)| {
                let old_range = old.range(minute.to).intersect(minute);
                let mut intervals: Vec<_> = current
                    .iter()
                    .filter(|(new_id, new)| {
                        retains_measured_support(
                            id,
                            old,
                            new_id,
                            new,
                            MeasuredReplayWitness::Physical,
                        )
                    })
                    .map(|(_, new)| new.range(minute.to).intersect(old_range))
                    .collect();
                intervals.sort_by_key(|range| range.from);
                replay_covers(old_range, &intervals)
            })
    }
}

fn retains_samples(
    previous: &PreviousEvidence,
    current: &[(String, Binding)],
    observations: &[ObservedSupport],
    metric: usize,
) -> bool {
    let segments: Vec<_> = previous
        .support
        .iter()
        .map(|row| MeasuredReplaySegment {
            id: row.1.id.as_str(),
            value: row,
        })
        .collect();
    previous
        .observations
        .iter()
        .filter(|old| old.metric.index() == metric)
        .all(|old| {
            let Some(segment) = replay_first_segment(&segments, &old.binding_id) else {
                return false;
            };
            let (id, binding) = *segment;
            let mut intervals: Vec<_> = observations
                .iter()
                .filter(|new| {
                    new.metric == old.metric
                        && current.iter().any(|(new_id, new_binding)| {
                            retains_measured_support(
                                id,
                                binding,
                                new_id,
                                new_binding,
                                MeasuredReplayWitness::Observation(&new.binding_id),
                            )
                        })
                })
                .flat_map(|new| {
                    new.intervals.iter().map(|&(from, to)| Range {
                        from: replay_sample_key(from.to_bits()),
                        to: replay_sample_key(to.to_bits()),
                    })
                })
                .collect();
            // Observed segments have finite coordinates. Keep their exact order,
            // including the equality of both zero encodings.
            intervals.sort_by_key(|range| range.from);
            old.intervals.iter().all(|&(from, to)| {
                replay_covers(
                    Range {
                        from: replay_sample_key(from.to_bits()),
                        to: replay_sample_key(to.to_bits()),
                    },
                    &intervals,
                )
            })
        })
}
