//! Publication decisions for retained daily allocation buckets.
use crate::allocation_bucket_coverage::{
    baseline_change, same_allocation, BoundaryEvent, BoundarySource,
};
use crate::sandbox_metrics::{MetricsError, Range, Result};
use crate::sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageEventKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationRow<'a> {
    pub owner: &'a str,
    pub created_at: u64,
    pub tracking_started_at: u64,
    pub revision: u64,
    pub observed_at: u64,
    pub source_seq: u64,
    pub source_revision: u64,
    pub lifecycle_complete: bool,
    pub allocation: &'a Allocation,
    pub coverage: Range,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationPlan {
    Keep,
    Replace,
    SameRevision { compare_summary: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_plan_rule(current, next, result)
))]
pub fn plan_publication(
    current: &PublicationRow<'_>,
    next: &PublicationRow<'_>,
) -> Result<PublicationPlan> {
    if current.owner != next.owner
        || current.created_at != next.created_at
        || current.tracking_started_at != next.tracking_started_at
        || current.revision > next.revision
        || current.observed_at > next.observed_at
        || current.source_seq > next.source_seq
        || current.source_revision > next.source_revision
    {
        return Err(MetricsError::Unavailable);
    }
    let lifecycle = baseline_change(
        (current.revision, current.lifecycle_complete),
        (next.revision, next.lifecycle_complete),
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(matching_origin(current, next));
        assert(publication_head_advances(current, next));
    }
    let baseline_unchanged = lifecycle?;
    if baseline_unchanged && current.coverage.to > next.coverage.to {
        return Ok(PublicationPlan::Keep);
    }
    if current.revision != next.revision {
        return Ok(PublicationPlan::Replace);
    }
    if current.source_seq != next.source_seq
        || current.source_revision != next.source_revision
        || current.observed_at != next.observed_at
        || !same_allocation(current.allocation, next.allocation)
    {
        return Err(MetricsError::Unavailable);
    }
    Ok(PublicationPlan::SameRevision {
        compare_summary: current.coverage.from == next.coverage.from
            && current.coverage.to == next.coverage.to,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const UTC_DAY_SECONDS: u64 = 86_400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const UTC_HOUR_SECONDS: u64 = 3_600;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const BUCKET_RETENTION_SECONDS: u64 = 32 * UTC_DAY_SECONDS;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_STORED_DAY: u64 = i64::MAX as u64 / 1_000 - BUCKET_RETENTION_SECONDS;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SummaryMetadata<'a> {
    pub version: u32,
    pub day: u64,
    pub revision: u64,
    pub coverage: Range,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub created_at: u64,
    pub tracking_started_at: u64,
    pub observed_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures summary_metadata_rule(row, result)
))]
pub fn validate_summary_metadata(row: &SummaryMetadata<'_>) -> Result<()> {
    if row.version != 1
        || row.day % UTC_DAY_SECONDS != 0
        || row.day > MAX_STORED_DAY
        || row.revision > i64::MAX as u64
        || row.coverage.from != row.day
        || row.coverage.to <= row.day
        || row.coverage.to > row.day + UTC_DAY_SECONDS
        || row.coverage.to % UTC_HOUR_SECONDS != 0
        || row.sandbox_id.is_empty()
        || row.owner.is_empty()
        || row.created_at > row.tracking_started_at
        || row.tracking_started_at > row.observed_at
    {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures summary_period_rule(range, unknown, projected, complete, result)
))]
pub fn validate_summary_period(
    range: Range,
    unknown: u64,
    projected: u64,
    complete: bool,
) -> Result<()> {
    let width = range.seconds();
    if unknown > width || projected > width || (complete && unknown != 0) {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MaterializationRange {
    Refuse,
    Accept,
    DayEndOverflow,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures materialization_range_rule(requested, queried_to, event_count, result)
))]
pub fn plan_materialization_range(
    requested: Range,
    queried_to: u64,
    event_count: usize,
) -> MaterializationRange {
    if event_count > 100_000
        || requested.from >= requested.to
        || requested.to - requested.from > UTC_DAY_SECONDS
        || requested.from % UTC_DAY_SECONDS != 0
        || requested.to % UTC_HOUR_SECONDS != 0
        || queried_to < requested.to
    {
        return MaterializationRange::Refuse;
    }
    match requested.from.checked_add(UTC_DAY_SECONDS) {
        Some(end) if queried_to <= end => MaterializationRange::Accept,
        Some(_) => MaterializationRange::Refuse,
        None => MaterializationRange::DayEndOverflow,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures raw_event_intersection_rule(query, interval, result)
))]
pub fn raw_event_intersects(query: Range, interval: Range) -> bool {
    (interval.to > query.from || (interval.from == query.from && interval.to == query.from))
        && interval.from < query.to
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_summary_length_rule(payload_len, reading, result)
))]
pub fn validate_summary_length(payload_len: usize, reading: bool) -> Result<()> {
    if payload_len <= 2 * 1024 * 1024 {
        Ok(())
    } else if reading {
        Err(MetricsError::Unavailable)
    } else {
        Err(MetricsError::Busy)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SummaryKey<'a> {
    pub key: &'a str,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub day: i64,
    pub revision: i64,
    pub cutoff: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredSummaryKey<'a> {
    pub key: Option<&'a str>,
    pub sandbox_id: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub day: Option<i64>,
    pub revision: Option<i64>,
    pub cutoff: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures summary_key_rule(expected, stored, hours, result)
))]
pub fn validate_summary_key(
    expected: SummaryKey<'_>,
    stored: StoredSummaryKey<'_>,
    hours: usize,
) -> Result<()> {
    if hours == 0
        && optional_text_matches(stored.key, expected.key)
        && optional_text_matches(stored.sandbox_id, expected.sandbox_id)
        && optional_text_matches(stored.owner, expected.owner)
        && stored.day == Some(expected.day)
        && stored.revision == Some(expected.revision)
        && stored.cutoff == Some(expected.cutoff)
    {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures optional_text_matches_rule(stored, expected, result)
))]
pub fn optional_text_matches(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredProjectionVersion {
    Missing,
    Int32(i32),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures current_projection_rule(version, result)
))]
pub fn is_current_projection(version: StoredProjectionVersion) -> bool {
    !matches!(
        version,
        StoredProjectionVersion::Missing | StoredProjectionVersion::Int32(1 | 2)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures schema_version_rule(version, result)
))]
pub fn check_bucket_schema_version(version: Option<i64>) -> Result<()> {
    if version == Some(1) {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures summary_header_rule(day, expected, actual, index, result)
))]
pub fn check_hour_slot(day: u64, expected: Range, actual: Range, index: usize) -> Result<()> {
    let offset = (index as u64)
        .checked_mul(UTC_HOUR_SECONDS)
        .ok_or(MetricsError::Unavailable)?;
    let from = day.checked_add(offset).ok_or(MetricsError::Unavailable)?;
    let to = from
        .checked_add(UTC_HOUR_SECONDS)
        .ok_or(MetricsError::Unavailable)?;
    if expected.from <= from && to <= expected.to && actual.from == from && actual.to == to {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BucketReadAdmission {
    Busy,
    Empty,
    Query,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_publication_admission_rule(sandbox_count, range, result)
))]
pub fn admit_bucket_read(sandbox_count: usize, range: Range) -> BucketReadAdmission {
    if sandbox_count > 200 || range.seconds() > 30 * UTC_DAY_SECONDS || range.from > range.to {
        BucketReadAdmission::Busy
    } else if sandbox_count == 0 || range.from == range.to {
        BucketReadAdmission::Empty
    } else {
        BucketReadAdmission::Query
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BucketDates {
    pub first_seen_day: u64,
    pub end_exclusive: u64,
    pub first_partial: Option<u64>,
    pub last_partial: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_dates_rule(range, result)
))]
pub fn plan_bucket_dates(range: Range) -> BucketDates {
    let first_seen_day = range.from / UTC_DAY_SECONDS * UTC_DAY_SECONDS;
    let last_seen_day = range.to / UTC_DAY_SECONDS * UTC_DAY_SECONDS;
    let first_partial = if range.from != first_seen_day {
        Some(first_seen_day)
    } else {
        None
    };
    let last_partial = if range.to != last_seen_day && first_partial != Some(last_seen_day) {
        Some(last_seen_day)
    } else {
        None
    };
    BucketDates {
        first_seen_day,
        end_exclusive: range.to,
        first_partial,
        last_partial,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_page_bytes_rule(prior, incoming, result)
))]
pub fn append_page_bytes(prior: usize, incoming: usize) -> Result<usize> {
    match prior.checked_add(incoming) {
        Some(total) if total <= 64 * 1024 * 1024 => Ok(total),
        _ => Err(MetricsError::Busy),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_page_row_rule(identities@, sandbox_id, requested, day, total_keys, selected_ids@, result)
))]
pub fn validate_page_row(
    identities: &[&str],
    sandbox_id: &str,
    requested: Range,
    day: u64,
    total_keys: usize,
    selected_ids: &[&str],
) -> Result<()> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= identities.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] identities@[i])@ != sandbox_id@,
        decreases identities.len() - index,
    ))]
    while index < identities.len() {
        if identities[index] == sandbox_id {
            let first = requested.from / UTC_DAY_SECONDS * UTC_DAY_SECONDS;
            if day < first || day >= requested.to || total_keys / 31 >= selected_ids.len() {
                return Err(MetricsError::Unavailable);
            }
            return Ok(());
        }
        index += 1;
    }
    Err(MetricsError::Unavailable)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures finite_nonnegative_amount_rule(bits, result)
))]
pub fn finite_nonnegative_amount(bits: u64) -> bool {
    bits < 0x7ff0_0000_0000_0000 || bits == 0x8000_0000_0000_0000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures summary_hour_count_rule(total, hours, result)
))]
pub fn check_hour_count(total: Range, hours: usize) -> Result<()> {
    if hours as u64 == total.seconds() / UTC_HOUR_SECONDS {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures expectation_start_rule(range, created_at, result)
))]
pub fn expectation_start(range: Range, created_at: u64) -> u64 {
    range.from.max(created_at).min(range.to)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures expectation_advance_rule(cursor, limit, expectation, result)
))]
pub fn advance_expectation(cursor: u64, limit: u64, expectation: Range) -> Result<u64> {
    if expectation.from == cursor && cursor < expectation.to && expectation.to <= limit {
        Ok(expectation.to)
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures expectation_finish_rule(cursor, end, result)
))]
pub fn finish_expectations(cursor: u64, end: u64) -> Result<()> {
    if cursor == end {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PriorBoundary<'a> {
    pub source: BoundarySource,
    pub events: &'a [BoundaryEvent],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_replacement_rule(prior, next, result)
))]
pub fn boundary_replacement(
    prior: Option<PriorBoundary<'_>>,
    next: Option<PriorBoundary<'_>>,
) -> Result<()> {
    let (Some(prior), Some(next)) = (prior, next) else {
        return Ok(());
    };
    if prior.source.queried_to > next.source.queried_to {
        return Err(MetricsError::Unavailable);
    }
    if prior.source.queried_to < next.source.queried_to {
        return Ok(());
    }
    if prior.source.scope_valid != next.source.scope_valid
        || !same_boundary_events(prior.events, next.events)
    {
        return Err(MetricsError::Unavailable);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures same_boundary_events_rule(prior@, next@, result)
))]
pub fn same_boundary_events(prior: &[BoundaryEvent], next: &[BoundaryEvent]) -> bool {
    if prior.len() != next.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prior.len(), prior.len() == next.len(),
            forall |i: int| 0 <= i < index ==> same_boundary_event(#[trigger] &prior@[i], &next@[i]),
        decreases prior.len() - index,
    ))]
    while index < prior.len() {
        let left = &prior[index];
        let right = &next[index];
        if left.revision != right.revision
            || !same_event_kind(left.kind, right.kind)
            || left.started_at != right.started_at
            || left.ended_at != right.ended_at
            || !same_allocation(&left.allocation, &right.allocation)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!same_boundary_event(left, right));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures event_kind_equality_rule(left, right, result)
))]
pub fn same_event_kind(left: UsageEventKind, right: UsageEventKind) -> bool {
    use UsageEventKind::*;
    matches!(
        (left, right),
        (Created, Created)
            | (Started, Started)
            | (Paused, Paused)
            | (Resumed, Resumed)
            | (Terminated, Terminated)
            | (ResourcesChanged, ResourcesChanged)
            | (StateChanged, StateChanged)
            | (Checkpoint, Checkpoint)
            | (Baseline, Baseline)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures materialization_events_rule(state, events@, result)
))]
pub fn validate_materialization_events(state: &SandboxUsage, events: &[UsageEvent]) -> Result<()> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(),
            forall |i: int| 0 <= i < index ==>
                materialization_event_valid(state, #[trigger] &events@[i])
                && (i > 0 ==> events@[i - 1].revision < events@[i].revision),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let event = &events[index];
        if event.revision > state.revision
            || event.ended_at > state.last_observed_at
            || event.started_at > event.ended_at
            || (index != 0 && events[index - 1].revision >= event.revision)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if materialization_events_valid(state, events@) {
                    assert(materialization_event_valid(state, &events@[index as int]));
                }
            }
            return Err(MetricsError::Unavailable);
        }
        index += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BucketCursorKind {
    Summary,
    Partial,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_cursor_rule(dates, result@)
))]
pub fn bucket_cursor_plan(dates: &BucketDates) -> Vec<BucketCursorKind> {
    let mut passes = Vec::new();
    passes.push(BucketCursorKind::Summary);
    if dates.first_partial.is_some() || dates.last_partial.is_some() {
        passes.push(BucketCursorKind::Partial);
    }
    passes
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_integer_rule(actual, expected, result)
))]
pub fn validate_stored_integer(actual: Option<i64>, expected: i64) -> Result<()> {
    if actual == Some(expected) {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_insert_rule(prior_present, result)
))]
pub fn confirm_bucket_insert(prior_present: bool) -> Result<()> {
    if prior_present {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures allocation_bucket_key_rule(sandbox, day, result@),
    decreases day,
))]
pub fn allocation_bucket_key(sandbox: &str, day: u64) -> String {
    let mut key = if day >= 10 {
        allocation_bucket_key(sandbox, day / 10)
    } else {
        let mut key = sandbox.to_owned();
        key.push(':');
        key
    };
    key.push((b'0' + (day % 10) as u8) as char);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(bucket_day_digits, 2);
        assert(key@ =~= sandbox@ + seq![':'] + bucket_day_digits(day));
    }
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublicationDigests<'a> {
    pub content: Option<&'a str>,
    pub revision_evidence: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationDigestCheck {
    Allow,
    Refuse,
    CompareBson,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_digest_rule(version, plan, previous, incoming, result)
))]
pub fn check_publication_digests(
    version: StoredProjectionVersion,
    plan: &PublicationPlan,
    previous: Option<PublicationDigests<'_>>,
    incoming: Option<PublicationDigests<'_>>,
) -> PublicationDigestCheck {
    if !is_current_projection(version)
        || !matches!(
            plan,
            PublicationPlan::SameRevision {
                compare_summary: true
            }
        )
    {
        return PublicationDigestCheck::Allow;
    }

    match (previous, incoming) {
        (Some(previous), Some(incoming)) => {
            if same_digest(previous.content, incoming.content)
                && same_digest(previous.revision_evidence, incoming.revision_evidence)
            {
                PublicationDigestCheck::Allow
            } else {
                PublicationDigestCheck::Refuse
            }
        }
        _ => PublicationDigestCheck::CompareBson,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures optional_digest_equality(left, right, result)
))]
pub fn same_digest(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}
