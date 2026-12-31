use cma_usage::allocated_capture_rules::*;
use cma_usage::sandbox_usage::UsageEventKind;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn a_later_baseline_and_missing_revision_keep_a_gap() {
    let fresh = capture_link(true, 7, 60, 8, 60, &UsageEventKind::Baseline);
    let valid = capture_link(false, 7, 60, 8, 60, &UsageEventKind::Checkpoint);
    let baseline = capture_link(false, 7, 60, 8, 60, &UsageEventKind::Baseline);
    let gap = capture_link(false, 7, 59, 8, 60, &UsageEventKind::Checkpoint);
    let revision_gap = capture_link(false, 7, 60, 9, 60, &UsageEventKind::Checkpoint);
    assert(fresh.previous.is_none() && !fresh.gap && valid.previous == Some(7) && !valid.gap && baseline.previous == Some(7) && baseline.gap && gap.gap && revision_gap.gap); // checks capture_link_rule as capture_link with allocated_capture_rules::a_later_baseline_and_missing_revision_keep_a_gap in allocated_capture::retains_exact_capture_coordinates
}

pub fn capture_writes_source_first_and_fence_last() {
    let insert = capture_writes(true, 8, 77);
    let replace = capture_writes(false, 9, 88);
    assert(insert.steps@ == seq![CaptureWrite::Source, CaptureWrite::StreamInsert, CaptureWrite::CompletenessFence] && replace.steps@ == seq![CaptureWrite::Source, CaptureWrite::StreamReplace, CaptureWrite::CompletenessFence] && insert.revision == 8 && insert.ended == 77 && replace.revision == 9 && replace.ended == 88); // checks capture_writes_rule as capture_writes with allocated_capture_rules::capture_writes_source_first_and_fence_last in allocated_capture::retains_exact_capture_coordinates
}

pub fn the_parent_fence_uses_the_actual_owner() {
    let fields = capture_parent_fields("sandbox", "owner", "namespace", "issuer");
    assert(fields.sandbox@ == "sandbox"@ && fields.owner@ == "owner"@ && fields.namespace@ == "namespace"@ && fields.issuer@ == "issuer"@); // checks capture_parent_fields_rule as capture_parent_fields with allocated_capture_rules::the_parent_fence_uses_the_actual_owner in allocated_capture::retains_exact_capture_coordinates
}

pub fn the_stream_key_uses_sandbox_namespace_and_birth() {
    let fields = capture_key_fields("sandbox", "namespace", 59);
    assert(fields.0@ == "sandbox"@ && fields.1@ == "namespace"@ && fields.2 == 59); // checks capture_key_fields_rule as capture_key_fields with allocated_capture_rules::the_stream_key_uses_sandbox_namespace_and_birth in allocated_capture::retains_exact_capture_coordinates
}

pub fn resource_fields_exclude_released_homes_but_keep_partial_runtime() {
    let released = CaptureHome { released: true, receipt: Some(("home", "generation")) };
    let retained = CaptureHome { released: false, receipt: Some(("home", "generation")) };
    let partial = capture_resource_fields(Some(("runtime", None)), Some(released));
    let active = capture_resource_fields(Some(("runtime", Some(3))), Some(retained));
    assert((partial.runtime_id matches Some(id) && id@ == "runtime"@) && partial.runtime_generation.is_none() && partial.home_id.is_none() && partial.home_generation.is_none() && active.runtime_generation == Some(3) && (active.home_id matches Some(id) && id@ == "home"@) && (active.home_generation matches Some(generation) && generation@ == "generation"@)); // checks capture_resource_fields_rule as capture_resource_fields with allocated_capture_rules::resource_fields_exclude_released_homes_but_keep_partial_runtime in allocated_capture::retains_exact_capture_coordinates
}

pub fn source_and_successor_use_their_distinct_resource_snapshots() {
    let snapshots = capture_resources(3u64, 8u64);
    assert(snapshots.retained == 3 && snapshots.successor == 8); // checks capture_resources_rule as capture_resources with allocated_capture_rules::source_and_successor_use_their_distinct_resource_snapshots in allocated_capture::retains_exact_capture_coordinates
}

}
