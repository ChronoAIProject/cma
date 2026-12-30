use cma_usage::{measured_extent_millis, measured_residual_extend, measured_residual_plan, measured_residual_span, measured_span_covered, ContributionError};
use cma_usage::completeness_contract::Resource;
use cma_usage::sandbox_metrics::Range;
use vstd::prelude::*;

verus! {

fn check_measured_span_covered() {
    let physical = [Range { from: 50, to: 70 }, Range { from: 65, to: 90 }];
    let inverted = measured_span_covered(&physical, Range { from: 68, to: 67 });
    assert(inverted); // checks measured_span_covered_rule as export_measured_span_covered with check_measured_span_covered in measured_usage::measured_residual_intervals_preserve_containment_and_adjacency
    let selected = measured_span_covered(&physical, Range { from: 68, to: 90 });
    let overlaps_only = measured_span_covered(&physical, Range { from: 60, to: 90 });
    assert(selected && !overlaps_only);
}

fn check_measured_residual_span() {
    let physical = [Range { from: 50, to: 90 }];
    let existing = [Range { from: 70, to: 75 }];
    let bucket = Range { from: 60, to: 90 };
    let inside_existing = measured_residual_span(&physical, &existing, bucket, Range { from: 70, to: 75 });
    assert(!inside_existing); // checks measured_residual_span_rule as export_measured_residual_span with check_measured_residual_span in measured_usage::measured_residual_intervals_preserve_containment_and_adjacency
    let selected = measured_residual_span(&physical, &existing, bucket, Range { from: 75, to: 90 });
    let outside = measured_residual_span(&physical, &existing, bucket, Range { from: 50, to: 60 });
    let empty = measured_residual_span(&physical, &existing, bucket, Range { from: 80, to: 80 });
    assert(selected && !outside && !empty);
}

fn check_measured_residual_extend() {
    let joined = measured_residual_extend(Range { from: 60, to: 70 }, Range { from: 70, to: 90 });
    assert(joined matches Some(range) && range.from == 60 && range.to == 90); // checks measured_residual_extend_rule as export_measured_residual_extend with check_measured_residual_extend in measured_usage::measured_residual_intervals_preserve_containment_and_adjacency
    let gap = measured_residual_extend(Range { from: 60, to: 70 }, Range { from: 71, to: 90 });
    assert(gap.is_none());
}

fn check_measured_extent_millis() {
    let exact = measured_extent_millis(60);
    assert(exact == Some(60_000)); // checks measured_extent_millis_rule as export_measured_extent_millis with check_measured_extent_millis in measured_usage::measured_extent_requires_exact_decimal_and_unsigned_bounds
    let last = measured_extent_millis(18_446_744_073_709_551);
    let overflow = measured_extent_millis(18_446_744_073_709_552);
    assert(last == Some(18_446_744_073_709_551_000) && overflow.is_none());
}

fn check_measured_residual_plan(resource: &Resource) {
    let residual = [Range { from: 125, to: 155 }];
    let mismatch = measured_residual_plan(Some(false), &residual, None);
    assert(mismatch matches Err(ContributionError::ExtentMismatch)); // checks measured_residual_plan_rule as export_measured_residual_plan with check_measured_residual_plan in measured_usage::measured_contributions_preserve_refusal_order
    let overflow = measured_residual_plan(None, &residual, None);
    let missing = measured_residual_plan(Some(true), &residual, None);
    let empty = measured_residual_plan(Some(true), &[], None);
    let retained = measured_residual_plan(Some(true), &residual, Some(resource));
    assert(overflow matches Err(ContributionError::ExtentOverflow));
    assert(missing matches Err(ContributionError::MissingResource));
    assert(empty matches Ok(None));
    assert(retained matches Ok(Some(selected)) && selected == resource);
}

}
