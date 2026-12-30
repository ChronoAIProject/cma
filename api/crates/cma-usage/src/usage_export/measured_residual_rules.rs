use crate::{completeness_contract::Resource, range::Range};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_residual_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_span_covered_rule(ranges, span, result)
))]
pub fn measured_span_covered(ranges: &[Range], span: Range) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ranges.len(),
            forall |prior: int| 0 <= prior < index ==>
                !contains_span(#[trigger] ranges@[prior], span),
        decreases ranges.len() - index
    ))]
    while index < ranges.len() {
        let range = ranges[index];
        if range.from <= span.from && span.to <= range.to {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_residual_span_rule(physical, existing, bucket, span, result)
))]
pub fn measured_residual_span(
    physical: &[Range],
    existing: &[Range],
    bucket: Range,
    span: Range,
) -> bool {
    if span.from < bucket.from || span.to > bucket.to || span.to <= span.from {
        return false;
    }
    measured_span_covered(physical, span) && !measured_span_covered(existing, span)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_residual_extend_rule(previous, next, result)
))]
pub fn measured_residual_extend(previous: Range, next: Range) -> Option<Range> {
    if previous.to != next.from {
        return None;
    }
    Some(Range {
        from: previous.from,
        to: next.to,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_extent_millis_rule(seconds, result)
))]
pub fn measured_extent_millis(seconds: u64) -> Option<u64> {
    seconds.checked_mul(1000)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContributionError {
    MixedResource,
    ExtentOverflow,
    ExtentMismatch,
    MissingResource,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_residual_plan_rule(extent_matches, residual, resource, result)
))]
pub fn measured_residual_plan<'a>(
    extent_matches: Option<bool>,
    residual: &[Range],
    resource: Option<&'a Resource>,
) -> Result<Option<&'a Resource>, ContributionError> {
    match extent_matches {
        None => Err(ContributionError::ExtentOverflow),
        Some(false) => Err(ContributionError::ExtentMismatch),
        Some(true) if residual.is_empty() => Ok(None),
        Some(true) => match resource {
            Some(resource) => Ok(Some(resource)),
            None => Err(ContributionError::MissingResource),
        },
    }
}
