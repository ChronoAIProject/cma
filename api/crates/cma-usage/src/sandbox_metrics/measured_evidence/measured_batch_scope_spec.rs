verus! {

pub open spec fn scope_admission_rule(scope: ScopeInput<'_>, result: Result<(), BatchError>) -> bool {
    let restricted = |size: nat| 1 <= size <= 256;
    let scope_valid = restricted(scope.owner@.len()) && restricted(scope.sandbox@.len())
        && restricted(scope.window@.len()) && restricted(scope.rate_card@.len())
        && scope.rate_version > 0 && scope.from_ms as int % 1000 == 0
        && scope.to_ms as int % 1000 == 0 && 0 < scope.to_ms as int - scope.from_ms <= 900_000;
    result == if scope_valid { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn same_reference_rule(left: EvidenceIdentity<'_>, right: EvidenceIdentity<'_>, equal: bool) -> bool {
    equal <==> (left.id@, left.digest@) == (right.id@, right.digest@)
}

pub open spec fn correction_revision_rule(prior: Option<u64>, next: Result<u64, BatchError>) -> bool {
    let revision = match prior { Some(prior) => prior as int + 1, None => 1 };
    match next {
        Ok(next) => next as int == revision,
        Err(error) => error == BatchError::Conflict && revision > u64::MAX,
    }
}

pub open spec fn header_rule(
    versions: (u32, u32, u32), revision: u64, previous: Option<EvidenceIdentity<'_>>,
    cutoff: u64, requested_end: u64, result: Result<(), BatchError>,
) -> bool {
    let valid = versions == (1u32, 1u32, 1u32) && requested_end <= cutoff
        && ((revision == 1 && previous.is_none()) || (revision > 1 && previous.is_some()));
    result == if valid { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn scope_identity_rule(left: ScopeInput<'_>, right: ScopeInput<'_>, equal: bool) -> bool {
    equal <==> (left.owner@, left.sandbox@, left.window@, left.rate_card@, left.rate_version, left.from_ms, left.to_ms)
        == (right.owner@, right.sandbox@, right.window@, right.rate_card@, right.rate_version, right.from_ms, right.to_ms)
}

pub open spec fn correction_fence_rule(
    next: ScopeInput<'_>, prior: ScopeInput<'_>, cutoff: u64, prior_cutoff: u64,
    prior_revision: u64, result: Result<u64, BatchError>,
) -> bool {
    let revision = prior_revision as int + 1;
    let admitted = revision <= u64::MAX && prior_cutoff <= cutoff && scope_identity_rule(next, prior, true);
    match result {
        Ok(next) => admitted && next as int == revision,
        Err(error) => !admitted && error == BatchError::Conflict,
    }
}

pub open spec fn successor_fence_rule(
    next: ScopeInput<'_>, prior: ScopeInput<'_>, cutoff: u64, prior_cutoff: u64,
    revision: u64, prior_revision: u64, correction: Option<EvidenceIdentity<'_>>,
    original: EvidenceIdentity<'_>, result: Result<(), BatchError>,
) -> bool {
    let matching = correction matches Some(reference) && same_reference_rule(reference, original, true);
    let follows = matching && scope_identity_rule(next, prior, true) && prior_cutoff <= cutoff
        && revision as int == prior_revision as int + 1;
    result == if follows { Ok(()) } else { Err(BatchError::Conflict) }
}

pub open spec fn request_match_rule(
    retained: ScopeInput<'_>, provided: ScopeInput<'_>, cutoff: u64, expected_cutoff: u64,
    correction: Option<EvidenceIdentity<'_>>, expected_correction: Option<EvidenceIdentity<'_>>, matches: bool,
) -> bool {
    let same_correction = match (correction, expected_correction) {
        (Some(retained), Some(provided)) => same_reference_rule(retained, provided, true),
        (None, None) => true,
        _ => false,
    };
    matches <==> cutoff == expected_cutoff && scope_identity_rule(retained, provided, true) && same_correction
}

pub open spec fn same_bytes_rule(left: Seq<u8>, right: Seq<u8>, same: bool) -> bool {
    same <==> left =~= right
}


pub open spec fn interval_limit_rule(count: usize, result: Result<(), BatchError>) -> bool {
    result == if count <= 12_288 { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn metric_size_rule(counts: [usize; 3], result: Result<(), BatchError>) -> bool {
    result == if counts@[0] as int + counts@[1] + counts@[2] <= 12_288 {
        Ok(())
    } else {
        Err(BatchError::Invalid)
    }
}

pub open spec fn interval_edges_rule(
    first: Option<u64>, last: Option<u64>, start: u64, end: u64,
    result: Result<(), BatchError>,
) -> bool {
    result == if (first, last) == (Some(start), Some(end)) { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn digest_count_rule(rows: usize, digests: usize, result: Result<(), BatchError>) -> bool {
    result == if rows == digests { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn decimal_encoding_rule(text: Seq<u8>, valid: bool) -> bool {
    valid <==> 1 <= text.len() <= 400 && (text[0] != 48 || text.len() == 1)
        && (forall |i: int| 0 <= i < text.len() ==> 48 <= #[trigger] text[i] <= 57)
}


pub open spec fn is_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn digest_text_rule(value: Seq<u8>, valid: bool) -> bool {
    valid <==> value.len() == 64 && (forall |i: int| 0 <= i < value.len() ==> is_hex(#[trigger] value[i]))
}

pub open spec fn allocation_input_rule(
    revision: Option<u64>, digest: Option<&[u8]>, quantity_present: bool,
    status: IntervalStatus, plan: AllocationInput,
) -> bool {
    let material = revision matches Some(revision) && revision > 0 && quantity_present
        && (digest matches Some(digest) && digest_text_rule(digest@, true));
    let unmapped = revision.is_none() && digest.is_none() && !quantity_present && status is Unmapped;
    match plan {
        AllocationInput::Parse => material,
        AllocationInput::Missing => unmapped,
        AllocationInput::Refuse => !material && !unmapped,
    }
}

pub open spec fn interval_shape_rule(input: IntervalShapeInput, plan: IntervalShape) -> bool {
    let comparable = input.observed_quantity && input.derived && input.physical_series
        && input.allocation_valid && input.references >= 2 && input.expected == input.duration;
    let empty = !input.observed_quantity && !input.derived && match input.status {
        IntervalStatus::Pending => input.allocation_valid && input.expected == input.duration,
        IntervalStatus::Unmapped => (input.allocation_valid && input.expected == input.duration)
            || (!input.allocation_valid && input.expected == 0),
        IntervalStatus::NotRunning => !volume_metric_rule(input.metric, true) && input.allocation_valid && input.expected == 0,
        IntervalStatus::NotAllocated => volume_metric_rule(input.metric, true) && input.allocation_valid && input.expected == 0,
        _ => false,
    };
    match plan {
        IntervalShape::Unvalued => empty,
        IntervalShape::ParseMeasured => comparable && input.status is Measured,
        IntervalShape::CompareEstimated => comparable && input.status is Estimated,
        IntervalShape::Refuse => !empty && !(comparable && (input.status is Measured || input.status is Estimated)),
    }
}


pub open spec fn positive_interval_rule(from: u64, to: u64, value: Option<u64>) -> bool {
    match value {
        Some(duration) => from < to && from as int + duration == to,
        None => to <= from,
    }
}

pub open spec fn complete_allocation_rule(revision: Option<u64>, parsed: bool, expected: u64, duration: u64, valid: bool) -> bool {
    valid <==> expected <= duration && (revision.is_none() <==> !parsed)
}

pub open spec fn measured_unit_rule(metric: MetricKind, result: &str) -> bool {
    result@ == if metric is Cpu { "core_seconds"@ } else { "byte_milliseconds"@ }
}

pub open spec fn same_metric_rule(left: MetricKind, right: MetricKind, same: bool) -> bool {
    same <==> left == right
}

pub open spec fn volume_metric_rule(metric: MetricKind, volume: bool) -> bool {
    volume <==> metric is VolumeUsed || metric is VolumeCapacity
}


pub open spec fn text_binding_rule(actual: Option<&str>, expected: &str, result: Result<(), BatchError>) -> bool {
    let exact = actual matches Some(actual) && actual@ == expected@;
    result == if exact { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn retained_boundary_rule(left_end: u64, right_start: u64, result: Result<(), BatchError>) -> bool {
    result == if left_end == right_start { Ok(()) } else { Err(BatchError::Invalid) }
}

pub open spec fn magnitude_order_at(left: Seq<u8>, right: Seq<u8>, at: int, allowed: bool) -> bool {
    &&& 0 <= at < left.len()
    &&& left[at] != right[at]
    &&& (allowed <==> left[at] < right[at])
    &&& forall |i: int| 0 <= i < at ==> #[trigger] left[i] == right[i]
}

pub open spec fn magnitude_order_rule(left: Seq<u8>, right: Seq<u8>, allowed: bool) -> bool {
    if left.len() != right.len() {
        allowed == (left.len() < right.len())
    } else if left =~= right {
        allowed
    } else {
        exists |at: int| #[trigger] magnitude_order_at(left, right, at, allowed)
    }
}


pub open spec fn coverage_slot_rule(status: IntervalStatus, slot: usize) -> bool {
    &&& 1 <= slot <= 6
    &&& ((status is Measured) <==> slot == 1)
    &&& ((status is Estimated) <==> slot == 2)
    &&& ((status is Pending) <==> slot == 3)
    &&& ((status is Unmapped) <==> slot == 4)
    &&& ((status is NotRunning) <==> slot == 5)
    &&& ((status is NotAllocated) <==> slot == 6)
}

pub open spec fn coverage_value_rule(actual: Seq<u64>, expected: Seq<u64>, equal: bool) -> bool {
    equal <==> actual =~= expected
}

pub open spec fn coverage_step_rule(
    previous: Seq<u64>, expected: u64, from: u64, to: u64, status: IntervalStatus, step: CoverageStep,
) -> bool {
    let project = previous[0] as int + expected;
    let span = to as int - from;
    let actual = previous[step.slot as int] as int + span;
    &&& coverage_slot_rule(status, step.slot)
    &&& (step.expected.is_some() <==> project <= u64::MAX)
    &&& (step.expected matches Some(total) ==> total as int == project)
    &&& (step.duration.is_some() <==> 0 <= span && actual <= u64::MAX)
    &&& (step.duration matches Some(total) ==> total as int == actual)
}


pub open spec fn watermark_coordinates_rule(
    first: Option<u64>, last: Option<(u64, u64)>, result: Option<WatermarkCoordinates>,
) -> bool {
    match result {
        None => first.is_none() || last.is_none(),
        Some(result) => first == Some(result.first) && last == Some((result.last, result.source_seq)),
    }
}

pub open spec fn same_allocation_history_rule(
    before: Option<FrozenHistory<'_>>, after: Option<FrozenHistory<'_>>, equal: bool,
) -> bool {
    let identity = |row: FrozenHistory<'_>| (row.first, row.last, row.last_seq, row.hash@);
    equal <==> match (before, after) {
        (Some(before), Some(after)) => identity(before) == identity(after),
        (None, None) => true,
        _ => false,
    }
}


pub open spec fn stream_identity_rule(
    owner: &str, sandbox: &str, from: u64, to: u64, identity: StreamIdentity<'_>,
) -> bool {
    identity.namespace@ == "measured-evidence-stream-v1"@
        && (identity.owner@, identity.sandbox@, identity.from, identity.to) == (owner@, sandbox@, from, to)
}

pub open spec fn evidence_namespace_rule(stream: &str, revision: u64, identity: (&str, &str, u64)) -> bool {
    (identity.0@, identity.1@, identity.2) == ("measured-evidence-v1"@, stream@, revision)
}

pub open spec fn billed_metrics_rule(metrics: Seq<MetricKind>) -> bool {
    metrics =~= seq![MetricKind::Cpu, MetricKind::Memory, MetricKind::VolumeUsed]
}


pub open spec fn correction_has_change_rule(
    before: Seq<u8>, after: Seq<u8>, prior: Option<FrozenHistory<'_>>, next: Option<FrozenHistory<'_>>,
    result: Result<(), BatchError>,
) -> bool {
    result == if before =~= after && same_allocation_history_rule(prior, next, true) {
        Err(BatchError::Conflict)
    } else {
        Ok(())
    }
}

}
