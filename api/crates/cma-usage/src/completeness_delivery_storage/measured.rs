//! Measured completeness statement assembly in the original MongoDB session.
use super::{CompletenessStorage, MinuteOutcome};
use crate::{
    allocated_project::{ProjectError, ProjectionTransaction},
    allocated_stream_records::{hash, Captured, ResourceSnapshot},
    completeness_contract::{
        Basis, Contribution, ContributionKind, FactRef, Interval, Number, Position, Resource,
    },
    completeness_publication_rules::{CompletenessBindings, CompletenessResource},
    measured_completeness_rules::{
        measured_binding_kind, measured_binding_revisions, measured_capture_digest,
        measured_contribution_plan, measured_extent_matches, measured_extent_millis,
        measured_hold_write, measured_metric_quality, measured_metric_slots,
        measured_physical_binding, measured_publish_position, measured_record_ready,
        measured_residual_ranges, measured_selected_resource, measured_stage_outcome,
        measured_stage_scope, newer_measured_hold, MeasuredBindingRevision, MeasuredBindingScope,
        MeasuredContribution, MeasuredContributionAction, MeasuredHold, MeasuredHoldWrite,
        MeasuredRecordRead, MeasuredSource,
    },
    measured_export_records::{FactHead, MeasuredStream},
    sandbox_metrics::{Binding, Range},
    sandbox_usage_evidence::FrozenMeasuredMinute,
};
use mongodb::ClientSession;

pub struct MeasuredStatementInput<'a> {
    pub minute: u64,
    pub mapping_revision: i64,
    pub captures: &'a [Captured],
    pub bindings: &'a [Binding],
    pub resource: &'a ResourceSnapshot,
    pub frozen: Option<&'a FrozenMeasuredMinute>,
}

impl<T: ProjectionTransaction> CompletenessStorage<'_, T> {
    // formal: core — Use the actual retained statement and hold in the existing session. | measured_completeness_rules::measured_hold_write
    pub async fn stage_measured_hold(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        minute: u64,
        mapping_revision: i64,
        hold: Option<&str>,
        corrupt: fn() -> T::FenceError,
    ) -> Result<(), ProjectError<T::FenceError>> {
        let previous = self
            .retained_statement(session, &stream.source_stream, minute, Basis::Measured)
            .await?;
        let (mut previous, reason, revision) =
            match measured_hold_write(previous, hold, mapping_revision) {
                MeasuredHoldWrite::Skip => return Ok(()),
                MeasuredHoldWrite::Corrupt => return Err(ProjectError::Fence(corrupt())),
                MeasuredHoldWrite::Stage {
                    previous,
                    reason,
                    revision,
                } => (previous, reason, revision),
            };
        previous.producer_hold = Some(reason.to_owned());
        previous.measured_mapping_revision = Some(Number(revision));
        let outcome = self
            .stage_statement(session, &stream.source_stream, minute, previous)
            .await?;
        self.record_outcome(
            session,
            &stream.source_stream,
            minute,
            Basis::Measured,
            outcome,
        )
        .await
    }

    // formal: core — Validate the actual source and timeline before updating the measured statement. | measured_completeness_rules::measured_stage_scope
    pub async fn stage_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        input: &MeasuredStatementInput<'_>,
        head: &FactHead<ResourceSnapshot>,
        binding_segments: &(dyn Fn() -> Vec<Binding> + Sync),
        corrupt: fn() -> T::FenceError,
    ) -> Result<MinuteOutcome, ProjectError<T::FenceError>> {
        use ProjectError::Fence;
        if let Some(previous) = self
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Measured,
            )
            .await?
        {
            if newer_measured_hold(
                &MeasuredHold {
                    reason: previous.producer_hold.as_deref(),
                    mapping_revision: previous
                        .measured_mapping_revision
                        .map(|revision| revision.0),
                },
                input.mapping_revision,
            ) {
                return Ok(MinuteOutcome::Retry("newer_mapping_hold"));
            }
        }
        let retained = self
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Allocated,
            )
            .await?;
        let mut statement =
            match measured_record_ready(MeasuredRecordRead::AllocatedStatement(retained)) {
                Ok(statement) => statement,
                Err(outcome) => return Ok(outcome),
            };
        let allocated = MeasuredSource {
            epoch: &statement.source_epoch,
            owner: &statement.owner.subject,
            sandbox: &statement.sandbox_id,
        };
        let measured = MeasuredSource {
            epoch: &stream.source_epoch,
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
        };
        let (stage, overflowed) = measured_stage_scope(
            &allocated,
            &measured,
            input.minute,
            Range {
                from: statement.scope.start_ms.0,
                to: statement.scope.end_ms.0,
            },
            statement.timeline.len(),
            input.captures.len(),
        );
        debug_assert!(!overflowed, "attempt to multiply with overflow");
        let bucket = match measured_stage_outcome(stage) {
            Ok(bucket) => bucket,
            Err(outcome) => return Ok(outcome),
        };
        // The retained capture coordinates bind the measured fact to the immutable lifecycle.
        for (slice, capture) in statement.timeline.iter().zip(input.captures) {
            let matched = measured_capture_digest(
                capture,
                slice.source_revision.0,
                &slice.source_digest,
                |capture| capture.source.revision,
                |capture| {
                    serde_json::to_vec(capture)
                        .map(|bytes| hash(&bytes))
                        .map_err(|_| Fence(corrupt()))
                },
            )?;
            if !matched {
                return Ok(MinuteOutcome::Retry("timeline_source_changed"));
            }
        }
        let frozen = match measured_record_ready(MeasuredRecordRead::FrozenFact(input.frozen)) {
            Ok(frozen) => frozen,
            Err(outcome) => return Ok(outcome),
        };
        let fact = frozen.fact();
        let mut contributions = std::mem::take(&mut statement.contributions);
        let bindings = CompletenessBindings {
            compute: input.resource.runtime_id.as_deref(),
            compute_generation: input.resource.runtime_generation,
            home: input.resource.home_id.as_deref(),
            home_generation: input.resource.home_generation.as_deref(),
        };
        let binding_entries: Vec<_> = input
            .bindings
            .iter()
            .map(|binding| MeasuredBindingRevision {
                scope: MeasuredBindingScope {
                    kind: binding.kind,
                    sandbox: &binding.sandbox_id,
                    owner: &binding.owner_subject,
                },
                revision: binding.revision,
            })
            .collect();
        for (dimension, index) in measured_metric_slots() {
            let metric = &fact.metrics[index];
            let expected = MeasuredBindingScope {
                kind: measured_binding_kind(dimension),
                sandbox: &stream.sandbox_id,
                owner: &stream.owner,
            };
            let resource = match measured_selected_resource(dimension, &bindings) {
                CompletenessResource::Compute { id, generation } => Some(Resource {
                    id: id.to_owned(),
                    generation: generation.to_string(),
                }),
                CompletenessResource::Home { id, generation } => Some(Resource {
                    id: id.to_owned(),
                    generation: generation.to_owned(),
                }),
                CompletenessResource::None => None,
            };
            let binding_revisions: Vec<_> = measured_binding_revisions(&binding_entries, &expected)
                .into_iter()
                .map(Number)
                .collect();
            let mut existing = vec![];
            for contribution in &mut contributions {
                let selected = resource
                    .as_ref()
                    .map(|selected| (selected.id.as_str(), selected.generation.as_str()));
                let seconds = match measured_contribution_plan(
                    dimension,
                    &MeasuredContribution {
                        dimension: contribution.dimension,
                        id: &contribution.resource.id,
                        generation: &contribution.resource.generation,
                        interval_ms: Range {
                            from: contribution.interval.start_ms.0,
                            to: contribution.interval.end_ms.0,
                        },
                    },
                    selected,
                ) {
                    MeasuredContributionAction::Skip => continue,
                    MeasuredContributionAction::Hold => {
                        return Ok(MinuteOutcome::Held("mixed_resource_incarnation"))
                    }
                    MeasuredContributionAction::Update(seconds) => seconds,
                };
                existing.push(seconds);
                contribution.binding_revisions = binding_revisions.clone();
                contribution.facts = vec![head.fact_id.clone()];
                contribution.coverage =
                    measured_metric_quality(metric.quality, metric.quantity.as_deref());
            }
            let physical = binding_segments()
                .into_iter()
                .filter(|binding| {
                    measured_physical_binding(
                        &MeasuredBindingScope {
                            kind: binding.kind,
                            sandbox: &binding.sandbox_id,
                            owner: &binding.owner_subject,
                        },
                        &expected,
                        binding.proof_status,
                    )
                })
                .map(|binding| binding.range(bucket.to).intersect(bucket))
                .filter(|range| range.seconds() > 0)
                .collect::<Vec<_>>();
            let residual = measured_residual_ranges(&physical, &existing, bucket);
            let total =
                measured_extent_millis(&existing, &residual).ok_or_else(|| Fence(corrupt()))?;
            if !measured_extent_matches(&total.to_string(), &metric.expected_binding_ms) {
                return Ok(MinuteOutcome::Retry("measured_extent_mismatch"));
            }
            for range in residual {
                let resource = match measured_record_ready(MeasuredRecordRead::ResidualResource(
                    resource.clone(),
                )) {
                    Ok(resource) => resource,
                    Err(outcome) => return Ok(outcome),
                };
                contributions.push(Contribution {
                    dimension,
                    resource,
                    interval: Interval {
                        start_ms: Number(range.from * 1000),
                        end_ms: Number(range.to * 1000),
                    },
                    kind: ContributionKind::Residual,
                    binding_revisions: binding_revisions.clone(),
                    facts: vec![head.fact_id.clone()],
                    coverage: measured_metric_quality(metric.quality, metric.quantity.as_deref()),
                });
            }
        }
        let position =
            measured_publish_position(input.mapping_revision, stream.previous_digest.as_deref())
                .ok_or_else(|| Fence(corrupt()))?;
        statement.basis = Basis::Measured;
        statement.producer_hold = None;
        statement.measured_mapping_revision = Some(Number(position.revision));
        statement.positions.push(Position {
            basis: Basis::Measured,
            stream_id: stream.id.clone(),
            sequence: Number(stream.sequence),
            digest: position.digest.to_owned(),
        });
        statement.facts = vec![FactRef {
            stream_id: stream.id.clone(),
            fact_id: head.fact_id.clone(),
            event_id: head.event_id.clone(),
            event_digest: head.digest.clone(),
            evidence_revision: Number(head.revision),
        }];
        statement.contributions = contributions;
        self.stage_statement(session, &stream.source_stream, input.minute, statement)
            .await
    }
}
