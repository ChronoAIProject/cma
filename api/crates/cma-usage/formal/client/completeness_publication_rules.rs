use cma_usage::{completeness_contract::{Basis, Coverage, Dimension}, completeness_publication_rules::*};
use vstd::prelude::*;

verus! {

pub fn milliseconds_fit_the_signed_wire_limit() {
    let ordinary = completeness_millisecond(60);
    let last = completeness_millisecond(i64::MAX as u64 / 1000);
    let signed_overflow = completeness_millisecond(i64::MAX as u64 / 1000 + 1);
    let unsigned_overflow = completeness_millisecond(u64::MAX);
    assert(ordinary == Some(60000) && last == Some(9223372036854775000u64) && signed_overflow.is_none() && unsigned_overflow.is_none()); // checks completeness_millisecond_rule as completeness_millisecond with completeness_publication_rules::milliseconds_fit_the_signed_wire_limit in completeness_publication::retained_head_keeps_custody
}

pub fn stage_preserves_replay_and_retained_digest() {
    proof { reveal_strlit("stored"); reveal_strlit("new"); }
    let first = completeness_stage_head(None, "new");
    let same = completeness_stage_head(Some(PreviousCompleteness { semantic: Some("stored"), revision: None, digest: None }), "stored");
    let successor = completeness_stage_head(Some(PreviousCompleteness { semantic: Some("stored"), revision: Some(17), digest: Some("digest") }), "new");
    let no_digest = completeness_stage_head(Some(PreviousCompleteness { semantic: Some("stored"), revision: Some(17), digest: None }), "new");
    let overflow = completeness_stage_head(Some(PreviousCompleteness { semantic: Some("stored"), revision: Some(i64::MAX), digest: Some("digest") }), "new");
    assert((first matches CompletenessStage::Write { revision, previous_digest, insert_head } && revision == 1 && previous_digest.is_none() && insert_head) && same is Same && (successor matches CompletenessStage::Write { revision, previous_digest, insert_head } && revision == 18 && (previous_digest matches Some(digest) && digest@ == "digest"@) && !insert_head) && no_digest is Corrupt && overflow is Corrupt); // checks completeness_stage_head_rule as completeness_stage_head with completeness_publication_rules::stage_preserves_replay_and_retained_digest in completeness_publication::retained_head_keeps_custody
}

pub fn retained_statement_requires_the_actual_digest() {
    proof { reveal_strlit("stored"); reveal_strlit("changed"); }
    let same = completeness_retained_digest(Some("stored"), "stored");
    let changed = completeness_retained_digest(Some("stored"), "changed");
    let absent = completeness_retained_digest(None, "stored");
    assert(same && !changed && !absent); // checks completeness_retained_digest_rule as completeness_retained_digest with completeness_publication_rules::retained_statement_requires_the_actual_digest in completeness_publication::retained_head_keeps_custody
}

pub fn canonical_size_includes_its_exact_boundary() {
    let boundary = completeness_stage_size(524288);
    let overflow = completeness_stage_size(524289);
    assert(boundary && !overflow); // checks completeness_stage_size_rule as completeness_stage_size with completeness_publication_rules::canonical_size_includes_its_exact_boundary in completeness_publication::retained_head_keeps_custody
}


pub fn duplicate_minutes_select_the_first_matching_fact(candidates: &[Option<&str>])
    requires candidates@ == seq![Some("bucket"), None, Some("bucket")],
{
    proof { reveal_strlit("bucket"); reveal_strlit("other"); }
    let first = completeness_fact_bucket(candidates, "bucket");
    let missing = completeness_fact_bucket(candidates, "other");
    assert(first == Some(0usize) && missing.is_none()); // checks completeness_fact_bucket_rule as completeness_fact_bucket with completeness_publication_rules::duplicate_minutes_select_the_first_matching_fact in completeness_publication::retained_head_keeps_custody
}

pub fn extent_distinguishes_a_mismatch_from_missing_fields() {
    proof { reveal_strlit("start"); reveal_strlit("wrong"); }
    let full = completeness_fact_extent(Some("start"), Some("end"), "start", "end");
    let missing_start = completeness_fact_extent(None, Some("end"), "start", "end");
    let wrong_start = completeness_fact_extent(Some("wrong"), None, "start", "end");
    let missing_end = completeness_fact_extent(Some("start"), None, "start", "end");
    assert(full is Exact && missing_start is Corrupt && wrong_start is Retry && missing_end is Corrupt); // checks completeness_fact_extent_rule as completeness_fact_extent with completeness_publication_rules::extent_distinguishes_a_mismatch_from_missing_fields in completeness_publication::retained_head_keeps_custody
}

pub fn segment_checks_actual_capture_and_projection() {
    proof { reveal_strlit("owner"); reveal_strlit("different"); }
    let claim = LifecycleClaim { stream: "stream", owner: "owner", sandbox: "sandbox", start: 80, end: 120, cursor: 80 };
    let capture = LifecycleCapture { stream: "stream", owner: "owner", sandbox: "sandbox", source_gap: false, projection_hold: false, start: 78, end: 121, next_second: Some(120) };
    let other_owner = LifecycleCapture { owner: "different", ..capture };
    let behind = LifecycleCapture { next_second: Some(119), ..capture };
    let absent = LifecycleCapture { next_second: None, ..capture };
    let full = completeness_lifecycle_segment(&claim, &capture);
    let denied = completeness_lifecycle_segment(&claim, &other_owner);
    let unprojected = completeness_lifecycle_segment(&claim, &behind);
    let corrupt = completeness_lifecycle_segment(&claim, &absent);
    assert((full matches LifecycleSegment::Include { start, end } && start == 80 && end == 120) && denied is Retry && unprojected is Retry && corrupt is Corrupt); // checks completeness_lifecycle_segment_rule as completeness_lifecycle_segment with completeness_publication_rules::segment_checks_actual_capture_and_projection in completeness_publication::retained_head_keeps_custody
}

pub fn resource_uses_the_active_allocation_binding() {
    let bindings = CompletenessBindings { compute: Some("runtime"), compute_generation: Some(17), home: Some("home"), home_generation: Some("generation") };
    let cpu = completeness_resource(Dimension::Cpu, true, 1, &bindings);
    let disk = completeness_resource(Dimension::Disk, false, 1, &bindings);
    let stopped = completeness_resource(Dimension::Cpu, false, 1, &bindings);
    assert((cpu matches CompletenessResource::Compute { id, generation } && id@ == "runtime"@ && generation == 17) && (disk matches CompletenessResource::Home { id, generation } && id@ == "home"@ && generation@ == "generation"@) && stopped is None); // checks completeness_resource_rule as completeness_resource with completeness_publication_rules::resource_uses_the_active_allocation_binding in completeness_publication::retained_head_keeps_custody
}

pub fn observed_coverage_requires_the_actual_quantity() {
    proof {
        reveal_strlit("observed");
        reveal_strlit("partial");
        reveal_strlit("missing");
        reveal_strlit("estimated");
        reveal_strlit("0");
        reveal_strlit("00");
    }
    let zero = completeness_coverage(Some("observed"), Some("0"));
    let observed = completeness_coverage(Some("observed"), Some("00"));
    let missing = completeness_coverage(Some("observed"), None);
    let partial = completeness_coverage(Some("partial"), None);
    assert((zero matches Some(value) && value is ObservedZero) && (observed matches Some(value) && value is Observed) && missing.is_none() && (partial matches Some(value) && value is Partial)); // checks completeness_coverage_rule as completeness_coverage with completeness_publication_rules::observed_coverage_requires_the_actual_quantity in completeness_publication::retained_head_keeps_custody
}


pub fn basis_selects_exact_wire_quantity() {
    let cpu = completeness_quantity_coordinate(Basis::Allocated, Dimension::Cpu);
    let memory = completeness_quantity_coordinate(Basis::Measured, Dimension::Memory);
    let disk = completeness_quantity_coordinate(Basis::Allocated, Dimension::Disk);
    assert(cpu.0@ == "cpu"@ && cpu.1@ == "sandbox_cpu_millis_seconds"@ && memory.0@ == "memory"@ && memory.1@ == "sandbox_memory_working_set_byte_milliseconds_v1"@ && disk.0@ == "disk"@ && disk.1@ == "sandbox_disk_gib_seconds"@); // checks completeness_quantity_coordinate_rule as completeness_quantity_coordinate with completeness_publication_rules::basis_selects_exact_wire_quantity in completeness_publication::retained_head_keeps_custody
}

pub fn active_compute_and_disk_require_their_resources() {
    let id = 5u64;
    let both = completeness_resources_present(true, 1, Some(&id), Some(&id));
    let missing_compute = completeness_resources_present(true, 1, None, Some(&id));
    let missing_disk = completeness_resources_present(true, 1, Some(&id), None);
    let stopped = completeness_resources_present::<u64>(false, 0, None, None);
    assert(both && !missing_compute && !missing_disk && stopped); // checks completeness_resources_present_rule as completeness_resources_present with completeness_publication_rules::active_compute_and_disk_require_their_resources in completeness_publication::retained_head_keeps_custody
}

pub fn statement_uses_boundary_from_exact_scope() {
    let full = completeness_statement_boundaries(120, 120, 180);
    let partial = completeness_statement_boundaries(120, 121, 179);
    let overflow = completeness_statement_boundaries(u64::MAX, u64::MAX, u64::MAX);
    assert((full matches Some((left, right)) && left is Minute && right is Minute) && (partial matches Some((left, right)) && left is Birth && right is Retirement) && overflow.is_none()); // checks completeness_statement_boundaries_rule as completeness_statement_boundaries with completeness_publication_rules::statement_uses_boundary_from_exact_scope in completeness_publication::retained_head_keeps_custody
}

pub fn fact_part_uses_relative_minute_from_actual_capture() {
    let last_in_first = completeness_fact_part(3840, 60);
    let first_in_second = completeness_fact_part(3900, 60);
    let before_capture = completeness_fact_part(0, 60);
    assert(last_in_first == Some(0) && first_in_second == Some(1) && before_capture.is_none()); // checks completeness_fact_part_rule as completeness_fact_part with completeness_publication_rules::fact_part_uses_relative_minute_from_actual_capture in completeness_publication::retained_head_keeps_custody
}

pub fn semantic_dedup_removes_the_original_four_fields() {
    let fields = completeness_semantic_fields();
    assert(fields@ == seq!["statement_id", "revision", "previous_statement_digest", "positions"]); // checks completeness_semantic_fields_rule as completeness_semantic_fields with completeness_publication_rules::semantic_dedup_removes_the_original_four_fields in completeness_publication::retained_head_keeps_custody
}

pub fn projection_reaches_the_exact_lower_bound() {
    let reached = completeness_projection_through(5, 5);
    let next = completeness_projection_through(6, 5);
    let behind = completeness_projection_through(4, 5);
    assert(reached && next && !behind); // checks completeness_projection_through_rule as completeness_projection_through with completeness_publication_rules::projection_reaches_the_exact_lower_bound in completeness_publication::retained_head_keeps_custody
}

pub fn final_extent_must_match_both_ends() {
    let exact = completeness_projection_extent(120, 120);
    let short = completeness_projection_extent(119, 120);
    let long = completeness_projection_extent(121, 120);
    assert(exact && !short && !long); // checks completeness_projection_extent_rule as completeness_projection_extent with completeness_publication_rules::final_extent_must_match_both_ends in completeness_publication::retained_head_keeps_custody
}

pub fn capture_limit_stops_at_the_item_bound() {
    let room = completeness_capture_capacity(255);
    let full = completeness_capture_capacity(256);
    assert(room && !full); // checks completeness_capture_capacity_rule as completeness_capture_capacity with completeness_publication_rules::capture_limit_stops_at_the_item_bound in completeness_publication::retained_head_keeps_custody
}

pub fn both_retained_namespaces_belong_to_the_requested_stream() {
    proof { reveal_strlit("namespace"); reveal_strlit("other"); }
    let exact = completeness_prefix_namespace("namespace", "namespace", "namespace");
    let first_wrong = completeness_prefix_namespace("other", "namespace", "namespace");
    let prior_wrong = completeness_prefix_namespace("namespace", "other", "namespace");
    assert(exact && !first_wrong && !prior_wrong); // checks completeness_prefix_namespace_rule as completeness_prefix_namespace with completeness_publication_rules::both_retained_namespaces_belong_to_the_requested_stream in completeness_publication::retained_head_keeps_custody
}

}
