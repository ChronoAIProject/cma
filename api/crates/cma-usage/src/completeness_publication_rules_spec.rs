verus! {

pub open spec fn completeness_millisecond_rule(seconds: u64, result: Option<u64>) -> bool {
    let millis = (seconds as int) * 1000;
    match result {
        Some(value) => value as int == millis && value <= i64::MAX as u64,
        None => millis > i64::MAX as int,
    }
}

pub open spec fn completeness_stage_head_rule(
    previous: &Option<PreviousCompleteness<'_>>,
    semantic: &str,
    result: &CompletenessStage<'_>,
) -> bool {
    match previous {
        None => match result {
            CompletenessStage::Write { revision, previous_digest, insert_head } =>
                *revision == 1 && previous_digest.is_none() && *insert_head,
            _ => false,
        },
        Some(head) => {
            let same_semantic = head.semantic matches Some(retained) && retained@ == semantic@;
            let valid_successor = head.revision matches Some(revision)
                && -1 <= revision && revision < i64::MAX && head.digest.is_some();
            match result {
                CompletenessStage::Same => same_semantic,
                CompletenessStage::Corrupt => !same_semantic && !valid_successor,
                CompletenessStage::Write { revision, previous_digest, insert_head } =>
                    !same_semantic && valid_successor && !*insert_head
                    && *revision as int == head.revision.unwrap() as int + 1
                    && (head.digest matches Some(digest) && *previous_digest matches Some(bound)
                        && bound@ == digest@),
            }
        },
    }
}

pub open spec fn completeness_retained_digest_rule(
    retained: Option<&str>, actual: &str, result: bool,
) -> bool {
    result == (retained matches Some(digest) && digest@ == actual@)
}

pub open spec fn completeness_stage_size_rule(bytes: usize, result: bool) -> bool {
    result == (bytes as int <= 524288)
}


pub open spec fn fact_bucket_matches(candidate: Option<&str>, minute: &str) -> bool {
    candidate matches Some(bucket) && bucket@ == minute@
}

pub open spec fn completeness_fact_bucket_rule(
    candidates: Seq<Option<&str>>, minute: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(index) =>
            index < candidates.len() && fact_bucket_matches(candidates[index as int], minute)
            && (forall |i: int| 0 <= i < index ==> !fact_bucket_matches(#[trigger] candidates[i], minute)),
        None => forall |i: int| 0 <= i < candidates.len() ==> !fact_bucket_matches(#[trigger] candidates[i], minute),
    }
}

pub open spec fn completeness_fact_extent_rule(
    actual_start: Option<&str>, actual_end: Option<&str>, start: &str, end: &str,
    result: FactExtent,
) -> bool {
    let same_start = actual_start matches Some(bound) && bound@ == start@;
    let same_end = actual_end matches Some(bound) && bound@ == end@;
    match result {
        FactExtent::Corrupt => actual_start.is_none() || (same_start && actual_end.is_none()),
        FactExtent::Retry => (actual_start.is_some() && !same_start)
            || (same_start && actual_end.is_some() && !same_end),
        FactExtent::Exact => same_start && same_end,
    }
}

pub open spec fn completeness_lifecycle_segment_rule(
    claim: &LifecycleClaim<'_>, capture: &LifecycleCapture<'_>, result: LifecycleSegment,
) -> bool {
    let start = if claim.start > capture.start { claim.start } else { capture.start };
    let end = if claim.end < capture.end { claim.end } else { capture.end };
    let contiguous = !capture.source_gap && !capture.projection_hold && capture.stream@ == claim.stream@
        && capture.owner@ == claim.owner@ && capture.sandbox@ == claim.sandbox@
        && start == claim.cursor && start < end;
    let signed = end <= i64::MAX as u64;
    let projected = capture.next_second matches Some(next) && next as int >= end as int;
    match result {
        LifecycleSegment::Corrupt => contiguous && (!signed || capture.next_second.is_none()),
        LifecycleSegment::Retry => !contiguous || (signed && capture.next_second.is_some() && !projected),
        LifecycleSegment::Include { start: included_start, end: included_end } =>
            contiguous && signed && projected && included_start == start && included_end == end,
    }
}

pub open spec fn completeness_resource_rule(
    dimension: Dimension, running: bool, disk_gib: u32, bindings: &CompletenessBindings<'_>,
    result: CompletenessResource<'_>,
) -> bool {
    let compute = (dimension is Cpu || dimension is Memory) && running
        && bindings.compute.is_some() && bindings.compute_generation.is_some();
    let home = dimension is Disk && disk_gib > 0
        && bindings.home.is_some() && bindings.home_generation.is_some();
    match result {
        CompletenessResource::None => !compute && !home,
        CompletenessResource::Compute { id, generation } =>
            compute && id@ == bindings.compute.unwrap()@ && Some(generation) == bindings.compute_generation,
        CompletenessResource::Home { id, generation } =>
            home && id@ == bindings.home.unwrap()@ && generation@ == bindings.home_generation.unwrap()@,
    }
}

pub open spec fn completeness_coverage_rule(
    quality: Option<&str>, quantity: Option<&str>, result: Option<Coverage>,
) -> bool {
    let observed = (quality matches Some(text) && text@ == "observed"@) && quantity.is_some();
    let zero = quantity matches Some(value) && value@ == "0"@;
    let partial = (quality matches Some(text) && text@ == "partial"@);
    let missing = (quality matches Some(text) && text@ == "missing"@);
    let estimated = (quality matches Some(text) && text@ == "estimated"@);
    match result {
        Some(Coverage::ObservedZero) => observed && zero,
        Some(Coverage::Observed) => observed && !zero,
        Some(Coverage::Partial) => partial,
        Some(Coverage::Missing) => missing,
        Some(Coverage::Estimated) => estimated,
        _ => !observed && !partial && !missing && !estimated && result.is_none(),
    }
}


pub open spec fn completeness_quantity_coordinate_rule(
    basis: Basis, dimension: Dimension, result: (&str, &str),
) -> bool {
    let (label, quantity) = result;
    &&& (dimension is Cpu ==> label@ == "cpu"@
        && (basis is Allocated ==> quantity@ == "sandbox_cpu_millis_seconds"@)
        && (basis is Measured ==> quantity@ == "sandbox_cpu_core_nanoseconds_v1"@))
    &&& (dimension is Memory ==> label@ == "memory"@
        && (basis is Allocated ==> quantity@ == "sandbox_memory_mib_seconds"@)
        && (basis is Measured ==> quantity@ == "sandbox_memory_working_set_byte_milliseconds_v1"@))
    &&& (dimension is Disk ==> label@ == "disk"@
        && (basis is Allocated ==> quantity@ == "sandbox_disk_gib_seconds"@)
        && (basis is Measured ==> quantity@ == "sandbox_disk_used_byte_milliseconds_v1"@))
}

pub open spec fn completeness_resources_present_rule<T>(
    running: bool, disk_gib: u32, compute: Option<&T>, home: Option<&T>, result: bool,
) -> bool {
    !result == ((running && compute.is_none()) || (disk_gib > 0 && home.is_none()))
}

pub open spec fn completeness_statement_boundaries_rule(
    minute: u64, start: u64, end: u64, result: Option<(Boundary, Boundary)>,
) -> bool {
    let minute_end = minute as int + 60;
    match result {
        None => minute_end > u64::MAX,
        Some((left, right)) => {
            &&& minute_end <= u64::MAX
            &&& (start == minute ==> left is Minute)
            &&& (start != minute ==> left is Birth)
            &&& (end as int == minute_end ==> right is Minute)
            &&& (end as int != minute_end ==> right is Retirement)
        },
    }
}

pub open spec fn completeness_fact_part_rule(
    minute: u64, source_start: u64, result: Option<u64>,
) -> bool {
    let progress = minute as int / 60 - source_start as int / 60;
    match result {
        None => progress < 0,
        Some(part) => 0 <= progress && part as int == progress / MAX_FACTS as int,
    }
}

pub open spec fn completeness_semantic_fields_rule(result: [&str; 4]) -> bool {
    result@ == seq!["statement_id", "revision", "previous_statement_digest", "positions"]
}


pub open spec fn completeness_projection_through_rule(actual: u64, required: u64, result: bool) -> bool {
    !result == (actual < required)
}

pub open spec fn completeness_projection_extent_rule(actual: u64, end: u64, result: bool) -> bool {
    result == (actual == end)
}

pub open spec fn completeness_capture_capacity_rule(count: usize, result: bool) -> bool {
    !result == (count >= crate::completeness_contract::MAX_ITEMS)
}

pub open spec fn completeness_prefix_namespace_rule(first: &str, prior: &str, expected: &str, result: bool) -> bool {
    result == (first@ == expected@ && prior@ == expected@)
}

}
