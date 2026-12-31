use super::batch::BatchError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_batch_scope_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ScopeInput<'a> {
    pub owner: &'a [u8],
    pub sandbox: &'a [u8],
    pub window: &'a [u8],
    pub rate_card: &'a [u8],
    pub rate_version: u64,
    pub from_ms: u64,
    pub to_ms: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_admission_rule(scope, result)))]
pub fn validate_scope(scope: ScopeInput<'_>) -> Result<(), BatchError> {
    if scope.owner.is_empty()
        || scope.owner.len() > 256
        || scope.sandbox.is_empty()
        || scope.sandbox.len() > 256
        || scope.window.is_empty()
        || scope.window.len() > 256
        || scope.rate_card.is_empty()
        || scope.rate_card.len() > 256
        || scope.rate_version == 0
        || scope.from_ms % 1000 != 0
        || scope.to_ms % 1000 != 0
        || scope.from_ms >= scope.to_ms
        || scope.to_ms - scope.from_ms > 900_000
    {
        return Err(BatchError::Invalid);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EvidenceIdentity<'a> {
    pub id: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_reference_rule(left, right, result)))]
pub fn same_reference(left: EvidenceIdentity<'_>, right: EvidenceIdentity<'_>) -> bool {
    left.id == right.id && left.digest == right.digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures correction_revision_rule(prior, result)))]
pub fn correction_revision(prior: Option<u64>) -> Result<u64, BatchError> {
    match prior {
        None => Ok(1),
        Some(prior) => prior.checked_add(1).ok_or(BatchError::Conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures header_rule(
    versions, revision, previous, cutoff, requested_end, result,
)))]
pub fn validate_header(
    versions: (u32, u32, u32),
    revision: u64,
    previous: Option<EvidenceIdentity<'_>>,
    cutoff: u64,
    requested_end: u64,
) -> Result<(), BatchError> {
    if versions.0 != 1
        || versions.1 != 1
        || versions.2 != super::coverage::COVERAGE_POLICY_VERSION
        || cutoff < requested_end
        || revision == 0
        || (revision == 1) != previous.is_none()
    {
        return Err(BatchError::Invalid);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures scope_identity_rule(left, right, same)))]
pub fn same_scope(left: ScopeInput<'_>, right: ScopeInput<'_>) -> bool {
    same_bytes(left.owner, right.owner)
        && same_bytes(left.sandbox, right.sandbox)
        && same_bytes(left.window, right.window)
        && same_bytes(left.rate_card, right.rate_card)
        && left.rate_version == right.rate_version
        && left.from_ms == right.from_ms
        && left.to_ms == right.to_ms
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures correction_fence_rule(
    next, prior, cutoff, prior_cutoff, prior_revision, result,
)))]
pub fn admit_correction(
    next: ScopeInput<'_>,
    prior: ScopeInput<'_>,
    cutoff: u64,
    prior_cutoff: u64,
    prior_revision: u64,
) -> Result<u64, BatchError> {
    if !same_scope(next, prior) || cutoff < prior_cutoff {
        return Err(BatchError::Conflict);
    }
    correction_revision(Some(prior_revision))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures successor_fence_rule(
    next, prior, cutoff, prior_cutoff, revision, prior_revision, correction, original, result,
)))]
pub fn validate_successor_fence(
    next: ScopeInput<'_>,
    prior: ScopeInput<'_>,
    cutoff: u64,
    prior_cutoff: u64,
    revision: u64,
    prior_revision: u64,
    correction: Option<EvidenceIdentity<'_>>,
    original: EvidenceIdentity<'_>,
) -> Result<(), BatchError> {
    if admit_correction(next, prior, cutoff, prior_cutoff, prior_revision)? != revision {
        return Err(BatchError::Conflict);
    }
    match correction {
        Some(correction) if same_reference(correction, original) => Ok(()),
        _ => Err(BatchError::Conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures request_match_rule(
    retained, provided, cutoff, expected_cutoff, correction, expected_correction, matches,
)))]
pub fn matches_frozen_request(
    retained: ScopeInput<'_>,
    provided: ScopeInput<'_>,
    cutoff: u64,
    expected_cutoff: u64,
    correction: Option<EvidenceIdentity<'_>>,
    expected_correction: Option<EvidenceIdentity<'_>>,
) -> bool {
    if !same_scope(retained, provided) || cutoff != expected_cutoff {
        return false;
    }
    match (correction, expected_correction) {
        (Some(left), Some(right)) => same_reference(left, right),
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_bytes_rule(left@, right@, same)))]
pub fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    crate::completeness_delivery::first_difference(left, right).is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_INTERVALS: usize = 12_288;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interval_limit_rule(count, result)))]
pub fn require_interval_limit(count: usize) -> Result<(), BatchError> {
    if count > MAX_INTERVALS {
        return Err(BatchError::Invalid);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_size_rule(counts, result)))]
pub fn require_metric_sizes(counts: [usize; 3]) -> Result<(), BatchError> {
    require_interval_limit(counts[0])?;
    require_interval_limit(counts[1])?;
    require_interval_limit(counts[2])?;
    require_interval_limit(counts[0] + counts[1] + counts[2])
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures interval_edges_rule(first, last, start, end, result),
))]
pub fn validate_interval_edges(
    first: Option<u64>,
    last: Option<u64>,
    start: u64,
    end: u64,
) -> Result<(), BatchError> {
    if first != Some(start) || last != Some(end) {
        return Err(BatchError::Invalid);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures digest_count_rule(rows, digests, result),
))]
pub fn require_digest_count(rows: usize, digests: usize) -> Result<(), BatchError> {
    if rows == digests {
        Ok(())
    } else {
        Err(BatchError::Invalid)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures decimal_encoding_rule(text@, valid)))]
pub fn canonical_decimal(text: &[u8]) -> bool {
    if text.is_empty() || text.len() > 400 || (text.len() > 1 && text[0] == b'0') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= text.len(),
            forall |i: int| 0 <= i < index ==> 48 <= #[trigger] text@[i] <= 57,
        decreases text.len() - index,
    ))]
    while index < text.len() {
        if !matches!(text[index], b'0'..=b'9') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum IntervalStatus {
    Measured,
    Estimated,
    Pending,
    Unmapped,
    NotRunning,
    NotAllocated,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures digest_text_rule(value@, valid)))]
pub fn digest_text(value: &[u8]) -> bool {
    if value.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), value.len() == 64,
            forall |i: int| 0 <= i < index ==> is_hex(#[trigger] value@[i]),
        decreases value.len() - index,
    ))]
    while index < value.len() {
        if !matches!(value[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocationInput {
    Parse,
    Missing,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures allocation_input_rule(revision, digest, quantity_present, status, plan),
))]
pub fn allocation_input(
    revision: Option<u64>,
    digest: Option<&[u8]>,
    quantity_present: bool,
    status: IntervalStatus,
) -> AllocationInput {
    match (revision, digest, quantity_present, status) {
        (Some(revision), Some(digest), true, _) if revision != 0 && digest_text(digest) => {
            AllocationInput::Parse
        }
        (None, None, false, IntervalStatus::Unmapped) => AllocationInput::Missing,
        _ => AllocationInput::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IntervalShape {
    Refuse,
    Unvalued,
    ParseMeasured,
    CompareEstimated,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IntervalShapeInput {
    pub status: IntervalStatus,
    pub duration: u64,
    pub expected: u64,
    pub metric: MetricKind,
    pub allocation_valid: bool,
    pub observed_quantity: bool,
    pub physical_series: bool,
    pub references: usize,
    pub derived: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures interval_shape_rule(input, plan),
))]
pub fn interval_shape(input: IntervalShapeInput) -> IntervalShape {
    if !input.observed_quantity {
        if input.derived {
            return IntervalShape::Refuse;
        }
        let accepted = match input.status {
            IntervalStatus::Pending => input.allocation_valid && input.expected == input.duration,
            IntervalStatus::Unmapped => {
                input.expected
                    == if input.allocation_valid {
                        input.duration
                    } else {
                        0
                    }
            }
            IntervalStatus::NotRunning => {
                !volume_metric(input.metric) && input.allocation_valid && input.expected == 0
            }
            IntervalStatus::NotAllocated => {
                volume_metric(input.metric) && input.allocation_valid && input.expected == 0
            }
            _ => false,
        };
        return if accepted {
            IntervalShape::Unvalued
        } else {
            IntervalShape::Refuse
        };
    }
    if input.expected != input.duration
        || !input.physical_series
        || input.references < 2
        || !input.derived
        || !input.allocation_valid
    {
        return IntervalShape::Refuse;
    }
    match input.status {
        IntervalStatus::Measured => IntervalShape::ParseMeasured,
        IntervalStatus::Estimated => IntervalShape::CompareEstimated,
        _ => IntervalShape::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures positive_interval_rule(from, to, value)))]
pub fn positive_interval(from: u64, to: u64) -> Option<u64> {
    if from >= to {
        return None;
    }
    Some(to - from)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures complete_allocation_rule(revision, parsed, expected, duration, valid),
))]
pub fn complete_allocation(
    revision: Option<u64>,
    parsed: bool,
    expected: u64,
    duration: u64,
) -> bool {
    revision.is_some() == parsed && expected <= duration
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MetricKind {
    Cpu,
    Memory,
    VolumeUsed,
    VolumeCapacity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_unit_rule(metric, result)))]
pub fn measured_unit(metric: MetricKind) -> &'static str {
    match metric {
        MetricKind::Cpu => "core_seconds",
        _ => "byte_milliseconds",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_metric_rule(left, right, same)))]
pub fn matching_metric(left: MetricKind, right: MetricKind) -> bool {
    matches!(
        (left, right),
        (MetricKind::Cpu, MetricKind::Cpu)
            | (MetricKind::Memory, MetricKind::Memory)
            | (MetricKind::VolumeUsed, MetricKind::VolumeUsed)
            | (MetricKind::VolumeCapacity, MetricKind::VolumeCapacity)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(volume => ensures volume_metric_rule(metric, volume)))]
pub fn volume_metric(metric: MetricKind) -> bool {
    matches!(metric, MetricKind::VolumeUsed | MetricKind::VolumeCapacity)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures text_binding_rule(actual, expected, result),
))]
pub fn bind_retained_text(actual: Option<&str>, expected: &str) -> Result<(), BatchError> {
    match actual {
        Some(actual) if actual == expected => Ok(()),
        _ => Err(BatchError::Invalid),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_boundary_rule(left_end, right_start, result),
))]
pub fn adjacent_intervals(left_end: u64, right_start: u64) -> Result<(), BatchError> {
    if left_end == right_start {
        Ok(())
    } else {
        Err(BatchError::Invalid)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures magnitude_order_rule(left@, right@, allowed),
))]
pub fn magnitude_at_most(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return left.len() < right.len();
    }
    match crate::completeness_delivery::first_difference(left, right) {
        None => true,
        Some(index) => {
            let allowed = left[index] < right[index];
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(magnitude_order_at(left@, right@, index as int, allowed));
                assert(exists |at: int| #[trigger] magnitude_order_at(left@, right@, at, allowed)) by {
                    let at = index as int;
                    assert(magnitude_order_at(left@, right@, at, allowed));
                }
            }
            allowed
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(slot => ensures coverage_slot_rule(status, slot)))]
pub fn coverage_slot(status: IntervalStatus) -> usize {
    match status {
        IntervalStatus::Measured => 1,
        IntervalStatus::Estimated => 2,
        IntervalStatus::Pending => 3,
        IntervalStatus::Unmapped => 4,
        IntervalStatus::NotRunning => 5,
        IntervalStatus::NotAllocated => 6,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures coverage_value_rule(actual@, expected@, result)))]
pub fn identical_coverage(actual: [u64; 7], expected: [u64; 7]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 7,
            forall |i: int| 0 <= i < index ==> #[trigger] actual@[i] == expected@[i],
        decreases 7 - index,
    ))]
    while index < 7 {
        if actual[index] != expected[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CoverageStep {
    pub expected: Option<u64>,
    pub duration: Option<u64>,
    pub slot: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures coverage_step_rule(previous@, expected, from, to, status, step),
))]
pub fn coverage_step(
    previous: &[u64; 7],
    expected: u64,
    from: u64,
    to: u64,
    status: IntervalStatus,
) -> CoverageStep {
    let slot = coverage_slot(status);
    let duration = match to.checked_sub(from) {
        Some(elapsed) => previous[slot].checked_add(elapsed),
        None => None,
    };
    CoverageStep {
        expected: previous[0].checked_add(expected),
        duration,
        slot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WatermarkCoordinates {
    pub first: u64,
    pub last: u64,
    pub source_seq: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures watermark_coordinates_rule(first, last, result),
))]
pub fn watermark_coordinates(
    first: Option<u64>,
    last: Option<(u64, u64)>,
) -> Option<WatermarkCoordinates> {
    match (first, last) {
        (Some(first), Some((last, source_seq))) => Some(WatermarkCoordinates {
            first,
            last,
            source_seq,
        }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FrozenHistory<'a> {
    pub first: u64,
    pub last: u64,
    pub last_seq: u64,
    pub hash: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures same_allocation_history_rule(before, after, equal),
))]
pub fn same_allocation_history(
    before: Option<FrozenHistory<'_>>,
    after: Option<FrozenHistory<'_>>,
) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => {
            before.first == after.first
                && before.last == after.last
                && before.last_seq == after.last_seq
                && before.hash == after.hash
        }
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StreamIdentity<'a> {
    pub namespace: &'static str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub from: u64,
    pub to: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(identity =>
    ensures stream_identity_rule(owner, sandbox, from, to, identity),
))]
pub fn stream_identity<'a>(
    owner: &'a str,
    sandbox: &'a str,
    from: u64,
    to: u64,
) -> StreamIdentity<'a> {
    StreamIdentity {
        namespace: "measured-evidence-stream-v1",
        owner,
        sandbox,
        from,
        to,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(identity =>
    ensures evidence_namespace_rule(stream, revision, identity),
))]
pub fn evidence_namespace(stream: &str, revision: u64) -> (&'static str, &str, u64) {
    ("measured-evidence-v1", stream, revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(metrics => ensures billed_metrics_rule(metrics@)))]
pub fn billed_metrics() -> [MetricKind; 3] {
    [MetricKind::Cpu, MetricKind::Memory, MetricKind::VolumeUsed]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures correction_has_change_rule(before@, after@, prior, next, result),
))]
pub fn require_correction_change(
    before: &[u8],
    after: &[u8],
    prior: Option<FrozenHistory<'_>>,
    next: Option<FrozenHistory<'_>>,
) -> Result<(), BatchError> {
    if same_bytes(before, after) && same_allocation_history(prior, next) {
        return Err(BatchError::Conflict);
    }
    Ok(())
}
