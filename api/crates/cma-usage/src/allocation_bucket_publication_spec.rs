verus! {

use crate::allocation_bucket_coverage::allocation_equality_rule;

pub open spec fn matching_origin(current: &PublicationRow<'_>, next: &PublicationRow<'_>) -> bool {
    (current.owner@, current.created_at, current.tracking_started_at)
        == (next.owner@, next.created_at, next.tracking_started_at)
}

pub open spec fn publication_head_advances(current: &PublicationRow<'_>, next: &PublicationRow<'_>) -> bool {
    &&& current.revision <= next.revision
    &&& current.observed_at <= next.observed_at
    &&& current.source_seq <= next.source_seq
    &&& current.source_revision <= next.source_revision
}

pub open spec fn publication_plan_rule(
    current: &PublicationRow<'_>, next: &PublicationRow<'_>, result: Result<PublicationPlan>,
) -> bool {
    let same_revision = current.revision == next.revision;
    let same_baseline = current.lifecycle_complete == next.lifecycle_complete;
    let admissible_origin = matching_origin(current, next)
        && publication_head_advances(current, next)
        && (same_baseline || (current.lifecycle_complete && !same_revision));
    let keep = same_baseline && next.coverage.to < current.coverage.to;
    let exact_same_revision = (current.source_seq, current.source_revision, current.observed_at)
        == (next.source_seq, next.source_revision, next.observed_at)
        && allocation_equality_rule(current.allocation, next.allocation, true);
    let permitted = admissible_origin && (keep || !same_revision || exact_same_revision);
    match result {
        Ok(PublicationPlan::Keep) => permitted && keep,
        Ok(PublicationPlan::Replace) => permitted && !keep && !same_revision,
        Ok(PublicationPlan::SameRevision { compare_summary }) =>
            permitted && !keep && same_revision && compare_summary == (current.coverage == next.coverage),
        Err(MetricsError::Unavailable) => !permitted,
        Err(_) => false,
    }
}

pub open spec fn summary_metadata_rule(row: &SummaryMetadata<'_>, result: Result<()>) -> bool {
    let time = row.created_at <= row.tracking_started_at <= row.observed_at;
    let utc_day = row.day % 86_400 == 0
        && ((row.day as int + 32 * 86_400) * 1_000 <= i64::MAX as int);
    let hour_coverage = row.coverage.from == row.day
        && row.day < row.coverage.to <= row.day as int + 86_400
        && row.coverage.to % 3_600 == 0;
    let valid = row.version == 1 && row.revision as int <= i64::MAX as int
        && row.sandbox_id@.len() > 0 && row.owner@.len() > 0
        && time && utc_day && hour_coverage;
    result == if valid { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn summary_period_rule(
    range: Range, unknown: u64, projected: u64, complete: bool, result: Result<()>,
) -> bool {
    let width = vstd::math::max(0, range.to as int - range.from);
    result == if unknown <= width && projected <= width && (complete ==> unknown == 0) {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

pub open spec fn materialization_range_rule(
    requested: Range, queried_to: u64, event_count: usize, result: MaterializationRange,
) -> bool {
    let end = requested.from as int + 86_400;
    let aligned_inputs = event_count <= 100_000
        && requested.from < requested.to <= queried_to && requested.to <= end
        && requested.from % 86_400 == 0 && requested.to % 3_600 == 0;
    &&& (result is DayEndOverflow) <==> aligned_inputs && end > u64::MAX as int
    &&& (result is Accept) <==> aligned_inputs && queried_to as int <= end <= u64::MAX as int
    &&& (result is Refuse) <==> !aligned_inputs || (end <= u64::MAX as int && queried_to as int > end)
}

pub open spec fn raw_event_intersection_rule(query: Range, interval: Range, result: bool) -> bool {
    let exact_start = interval.from == query.from && interval.to == query.from;
    result <==> interval.from < query.to && (query.from < interval.to || exact_start)
}

pub open spec fn stored_summary_length_rule(
    bytes: usize, reading: bool, result: Result<()>,
) -> bool {
    &&& (result == Ok(())) <==> bytes <= 2_097_152
    &&& (result == Err(MetricsError::Unavailable)) <==> bytes > 2_097_152 && reading
    &&& (result == Err(MetricsError::Busy)) <==> bytes > 2_097_152 && !reading
    &&& result.is_ok() || result == Err(MetricsError::Busy) || result == Err(MetricsError::Unavailable)
}

pub open spec fn optional_text_matches_rule(actual: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> (actual matches Some(value) && value@ == expected@)
}

pub open spec fn summary_key_rule(
    expected: SummaryKey<'_>, stored: StoredSummaryKey<'_>, hours: usize, result: Result<()>,
) -> bool {
    let numeric_key = (stored.day, stored.revision, stored.cutoff)
        == (Some(expected.day), Some(expected.revision), Some(expected.cutoff));
    let identity = optional_text_matches_rule(stored.key, expected.key, true)
        && optional_text_matches_rule(stored.sandbox_id, expected.sandbox_id, true)
        && optional_text_matches_rule(stored.owner, expected.owner, true);
    result == if hours == 0 && numeric_key && identity { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn current_projection_rule(version: StoredProjectionVersion, result: bool) -> bool {
    let legacy = version is Missing || (version matches StoredProjectionVersion::Int32(value)
        && (value == 1 || value == 2));
    result <==> !legacy
}

pub open spec fn schema_version_rule(version: Option<i64>, result: Result<()>) -> bool {
    result == if version == Some(1) { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn summary_header_rule(
    day: u64, expected: Range, actual: Range, index: usize, result: Result<()>,
) -> bool {
    let first = day as int + index as int * 3_600;
    let last = first + 3_600;
    let exact = expected.from <= first && last <= expected.to
        && actual.from as int == first && actual.to as int == last;
    result == if exact { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn bucket_publication_admission_rule(
    sandbox_count: usize, range: Range, result: BucketReadAdmission,
) -> bool {
    let over_budget = sandbox_count > 200 || range.to as int - range.from > 30 * 86_400;
    let invalid = range.to < range.from;
    let no_rows = sandbox_count == 0 || range.from == range.to;
    &&& (result is Busy) <==> over_budget || invalid
    &&& (result is Empty) <==> !over_budget && !invalid && no_rows
    &&& (result is Query) <==> !over_budget && !invalid && !no_rows
}

pub open spec fn bucket_dates_rule(range: Range, result: BucketDates) -> bool {
    let first = (range.from as int / 86_400) * 86_400;
    let last = (range.to as int / 86_400) * 86_400;
    let start_partial = range.from as int != first;
    let end_partial = range.to as int != last && (!start_partial || first != last);
    &&& result.first_seen_day as int == first
    &&& result.end_exclusive == range.to
    &&& result.first_partial == if start_partial { Some(first as u64) } else { None }
    &&& result.last_partial == if end_partial { Some(last as u64) } else { None }
}

pub open spec fn bucket_page_bytes_rule(
    prior: usize, incoming: usize, result: Result<usize>,
) -> bool {
    let total = prior as int + incoming;
    result == if total <= 64 * 1024 * 1024 { Ok(total as usize) } else { Err(MetricsError::Busy) }
}

pub open spec fn bucket_page_row_rule(
    identities: Seq<&str>, sandbox_id: &str, requested: Range, day: u64,
    total_keys: usize, selected_ids: Seq<&str>, result: Result<()>,
) -> bool {
    let member = exists |i: int| 0 <= i < identities.len()
        && (#[trigger] identities[i])@ == sandbox_id@;
    let first = (requested.from as int / 86_400) * 86_400;
    result == if member && first <= day < requested.to && total_keys < selected_ids.len() * 31 {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

pub open spec fn finite_nonnegative_amount_rule(bits: u64, result: bool) -> bool {
    let sign = bits as int / 0x8000_0000_0000_0000;
    let magnitude = bits as int % 0x8000_0000_0000_0000;
    let exponent = magnitude / 0x0010_0000_0000_0000;
    result <==> exponent < 0x7ff && (sign == 0 || magnitude == 0)
}

pub open spec fn summary_hour_count_rule(total: Range, hours: usize, result: Result<()>) -> bool {
    let width = vstd::math::max(0, total.to as int - total.from);
    result == if hours as int == width / 3_600 { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn expectation_start_rule(range: Range, created_at: u64, result: u64) -> bool {
    result as int == vstd::math::min(range.to as int, vstd::math::max(range.from as int, created_at as int))
}

pub open spec fn expectation_advance_rule(
    cursor: u64, limit: u64, span: Range, result: Result<u64>,
) -> bool {
    result == if span.from == cursor && span.from < span.to <= limit {
        Ok(span.to)
    } else {
        Err(MetricsError::Unavailable)
    }
}

pub open spec fn expectation_finish_rule(cursor: u64, end: u64, result: Result<()>) -> bool {
    result == if cursor == end { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn same_boundary_event(left: &BoundaryEvent, right: &BoundaryEvent) -> bool {
    (left.revision, left.kind, left.started_at, left.ended_at)
        == (right.revision, right.kind, right.started_at, right.ended_at)
        && allocation_equality_rule(&left.allocation, &right.allocation, true)
}

pub open spec fn same_boundary_events_rule(
    prior: Seq<BoundaryEvent>, next: Seq<BoundaryEvent>, result: bool,
) -> bool {
    result <==> prior.len() == next.len()
        && forall |i: int| 0 <= i < prior.len() ==> same_boundary_event(#[trigger] &prior[i], &next[i])
}

pub open spec fn boundary_replacement_rule(
    prior: Option<PriorBoundary<'_>>, next: Option<PriorBoundary<'_>>, result: Result<()>,
) -> bool {
    let superseded = if let (Some(prior), Some(next)) = (prior, next) {
        prior.source.queried_to < next.source.queried_to
            || (prior.source.queried_to == next.source.queried_to
                && prior.source.scope_valid == next.source.scope_valid
                && same_boundary_events_rule(prior.events@, next.events@, true))
    } else {
        true
    };
    result == if superseded { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn event_kind_equality_rule(
    left: UsageEventKind, right: UsageEventKind, result: bool,
) -> bool {
    result <==> left == right
}

pub open spec fn materialization_event_valid(state: &SandboxUsage, event: &UsageEvent) -> bool {
    event.revision <= state.revision && event.started_at <= event.ended_at <= state.last_observed_at
}

pub open spec fn materialization_events_valid(state: &SandboxUsage, events: Seq<UsageEvent>) -> bool {
    forall |i: int| 0 <= i < events.len() ==> materialization_event_valid(state, #[trigger] &events[i])
        && (i > 0 ==> events[i - 1].revision < events[i].revision)
}

pub open spec fn materialization_events_rule(
    state: &SandboxUsage, events: Seq<UsageEvent>, result: Result<()>,
) -> bool {
    result == if materialization_events_valid(state, events) { Ok(()) } else { Err(MetricsError::Unavailable) }
}

pub open spec fn bucket_cursor_rule(
    dates: &BucketDates, result: Seq<BucketCursorKind>,
) -> bool {
    let has_partial = dates.first_partial.is_some() || dates.last_partial.is_some();
    result =~= if has_partial {
        seq![BucketCursorKind::Summary, BucketCursorKind::Partial]
    } else {
        seq![BucketCursorKind::Summary]
    }
}

pub open spec fn stored_integer_rule(actual: Option<i64>, expected: i64, result: Result<()>) -> bool {
    result == if actual matches Some(observed) && observed == expected {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

pub open spec fn bucket_insert_rule(prior_present: bool, result: Result<()>) -> bool {
    result == if prior_present { Err(MetricsError::Unavailable) } else { Ok(()) }
}

pub open spec fn bucket_day_digits(day: u64) -> Seq<char>
    decreases day,
{
    let digit = (48 + day % 10) as u8 as char;
    if day < 10 { seq![digit] } else { bucket_day_digits(day / 10).push(digit) }
}

pub open spec fn allocation_bucket_key_rule(sandbox: &str, day: u64, key: Seq<char>) -> bool {
    key == sandbox@ + seq![':'] + bucket_day_digits(day)
}


pub open spec fn digest_text_view(digest: Option<&str>) -> Option<Seq<char>> {
    match digest {
        Some(digest) => Some(digest@),
        None => None,
    }
}

pub open spec fn optional_digest_equality(
    left: Option<&str>,
    right: Option<&str>,
    result: bool,
) -> bool {
    result <==> digest_text_view(left) == digest_text_view(right)
}

pub open spec fn publication_digest_rule(
    version: StoredProjectionVersion,
    plan: &PublicationPlan,
    previous: Option<PublicationDigests<'_>>,
    incoming: Option<PublicationDigests<'_>>,
    result: PublicationDigestCheck,
) -> bool {
    let fenced = current_projection_rule(version, true)
        && (plan matches PublicationPlan::SameRevision { compare_summary } && *compare_summary);
    let typed = previous.is_some() && incoming.is_some();
    let exact = previous matches Some(previous) && incoming matches Some(incoming)
        && digest_text_view(previous.content) == digest_text_view(incoming.content)
        && digest_text_view(previous.revision_evidence) == digest_text_view(incoming.revision_evidence);
    &&& (result is Allow) <==> !fenced || exact
    &&& (result is Refuse) <==> fenced && typed && !exact
    &&& (result is CompareBson) <==> fenced && !typed
}

}
