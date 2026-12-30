//! Assemble measured lifecycle and residual contributions.
use super::{
    contribution_bindings::{contribution_binding_ranges, contribution_binding_revisions},
    input::MeasuredInput,
    records::MeasuredStream,
    residual::{measured_extent_matches, residual_ranges},
    resource::{contribution_resource, measured_resource_matches},
};
use crate::{
    completeness_contract::{Contribution, ContributionKind, Dimension, Interval, Number},
    sandbox_metrics::Range,
    sandbox_usage_evidence::MeasuredMinute,
    usage_export::{
        measured_completeness_rules::measured_contribution_coverage,
        measured_residual_rules::measured_residual_plan,
    },
};

pub use crate::usage_export::measured_residual_rules::ContributionError;

// formal: blocked — MeasuredInput bindings contain floating point, and the extent check formats decimal text. measured_residual_plan proves refusal priority and the selection of the residual resource. | measured_usage::measured_contributions_preserve_refusal_order
pub fn measured_contributions(
    input: &MeasuredInput,
    stream: &MeasuredStream,
    fact: &MeasuredMinute,
    fact_id: &str,
    mut contributions: Vec<Contribution>,
) -> Result<Vec<Contribution>, ContributionError> {
    let bucket = Range {
        from: input.minute,
        to: input.minute + 60,
    };
    for (index, dimension) in [Dimension::Cpu, Dimension::Memory, Dimension::Disk]
        .into_iter()
        .enumerate()
    {
        let metric = &fact.metrics[index];
        let coverage = measured_contribution_coverage(metric.quality, metric.quantity.as_deref());
        let (binding_kind, resource) = contribution_resource(&input.resource, dimension);
        let binding_revisions =
            contribution_binding_revisions(input, binding_kind, &stream.sandbox_id, &stream.owner);
        let mut existing = vec![];
        for contribution in contributions
            .iter_mut()
            .filter(|contribution| contribution.dimension == dimension)
        {
            if !measured_resource_matches(resource.as_ref(), &contribution.resource) {
                return Err(ContributionError::MixedResource);
            }
            existing.push(Range {
                from: contribution.interval.start_ms.0 / 1000,
                to: contribution.interval.end_ms.0 / 1000,
            });
            contribution.binding_revisions = binding_revisions.clone();
            contribution.facts = vec![fact_id.to_owned()];
            contribution.coverage = coverage;
        }
        let physical = contribution_binding_ranges(
            input,
            binding_kind,
            &stream.sandbox_id,
            &stream.owner,
            bucket,
        );
        let residual = residual_ranges(&physical, &existing, bucket);
        let extent_matches =
            measured_extent_matches(&existing, &residual, &metric.expected_binding_ms);
        let Some(resource) = measured_residual_plan(extent_matches, &residual, resource.as_ref())?
        else {
            continue;
        };
        for range in residual {
            contributions.push(Contribution {
                dimension,
                resource: resource.clone(),
                interval: Interval {
                    start_ms: Number(range.from * 1000),
                    end_ms: Number(range.to * 1000),
                },
                kind: ContributionKind::Residual,
                binding_revisions: binding_revisions.clone(),
                facts: vec![fact_id.to_owned()],
                coverage,
            });
        }
    }
    Ok(contributions)
}
