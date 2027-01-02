use crate::usage_outbox_rules::text_value;

verus! {

pub open spec fn measured_ledger_period_bounds_rule(
    bounds: &PeriodBounds, windows: usize, exact: Option<usize>, maximum: usize, accepted: bool,
) -> bool {
    accepted == (1 <= windows <= maximum
        && bounds.from_ms < bounds.to_ms <= bounds.cutoff_ms
        && (exact matches Some(selected) ==> selected == windows))
}

pub open spec fn measured_ledger_period_window_rule(
    owner: &str, sandbox: &str, cursor: u64, end: u64, window: &PeriodWindow<'_>, next: Option<u64>,
) -> bool {
    let original = text_value(Some(owner)) == text_value(Some(window.owner))
        && text_value(Some(sandbox)) == text_value(Some(window.sandbox));
    &&& (next.is_some() == (original && window.from_ms == cursor && window.to_ms <= end))
    &&& (next matches Some(boundary) ==> boundary == window.to_ms)
}

pub open spec fn measured_ledger_period_selection_rule(
    observed: &PeriodSelection<'_>, observed_cutoff: u64, cutoff: u64,
    exact: Option<&PeriodSelection<'_>>, accepted: bool,
) -> bool {
    accepted == (observed_cutoff <= cutoff && (exact matches Some(wanted) ==> {
        &&& observed.revision == wanted.revision
        &&& text_value(Some(observed.evidence_id)) == text_value(Some(wanted.evidence_id))
        &&& text_value(Some(observed.digest)) == text_value(Some(wanted.digest))
    }))
}

pub open spec fn measured_ledger_append_admission_rule(
    previous: Option<u64>, requested: u64, retained: usize, maximum: usize, allowed: bool,
) -> bool {
    let successor = match previous {
        None => requested == 1,
        Some(revision) => requested as int == revision as int + 1,
    };
    allowed == (retained < maximum && successor)
}

pub open spec fn measured_ledger_interval_claim_rule(matched: u64, inserted: bool, held: bool) -> bool {
    held == (matched == 1 || inserted)
}

pub open spec fn measured_ledger_commit_action_rule(commit: IndexedBackfillCommit, action: LedgerCommitAction) -> bool {
    &&& ((action is Return) == (commit is Committed))
    &&& ((action is Retry) == (commit is Retry))
    &&& ((action is ResolveRetained) == (commit is Unknown))
    &&& ((action is Unavailable) == (commit is Failed))
}

pub open spec fn ledger_correction_identity(key: Option<CorrectionKey<'_>>) -> Option<(Seq<char>, Seq<char>)> {
    match key {
        None => None,
        Some(value) => Some((value.evidence_id@, value.digest@)),
    }
}

pub open spec fn measured_ledger_correction_key_rule(
    requested: Option<CorrectionKey<'_>>, retained: Option<CorrectionKey<'_>>, matches: bool,
) -> bool {
    matches == (ledger_correction_identity(requested) == ledger_correction_identity(retained))
}

pub open spec fn ledger_scope_identity(scope: &LedgerScope<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u64, u64, Seq<char>, u64) {
    (scope.owner@, scope.sandbox@, scope.window@, scope.from_ms, scope.to_ms, scope.rate_card@, scope.rate_card_version)
}

pub open spec fn measured_ledger_scope_rule(
    requested: &LedgerScope<'_>, retained: &LedgerScope<'_>, matches: bool,
) -> bool {
    matches == (ledger_scope_identity(requested) == ledger_scope_identity(retained))
}

pub open spec fn ledger_request_identity(request: &LedgerRequest<'_>) -> (
    (Seq<char>, Seq<char>, Seq<char>, u64, u64, Seq<char>, u64), u64, Option<(Seq<char>, Seq<char>)>,
) {
    (ledger_scope_identity(&request.scope), request.cutoff_ms, ledger_correction_identity(request.correction))
}

pub open spec fn measured_ledger_request_rule(
    requested: &LedgerRequest<'_>, retained: &LedgerRequest<'_>, matches: bool,
) -> bool {
    matches == (ledger_request_identity(requested) == ledger_request_identity(retained))
}

pub open spec fn measured_ledger_history_row_rule(
    observed: Option<i64>, expected: i64, retained: usize, maximum: usize, accepted: bool,
) -> bool {
    accepted == (observed == Some(expected) && retained < maximum)
}

pub open spec fn measured_ledger_history_bytes_rule(
    retained: usize, incoming: usize, limit: usize, total: Option<usize>,
) -> bool {
    let sum = retained as int + incoming as int;
    &&& (total.is_some() == (sum <= limit as int))
    &&& (total matches Some(bytes) ==> bytes as int == sum)
}

pub open spec fn measured_ledger_lifecycle_identity_rule(
    expected: &LedgerSubject<'_>, observed: &LedgerSubject<'_>,
    expected_revision: Option<u64>, observed_revision: u64, matches: bool,
) -> bool {
    let revision = match expected_revision {
        None => observed_revision > 0,
        Some(required) => observed_revision == required,
    };
    matches == (revision && (expected.owner@, expected.sandbox@) == (observed.owner@, observed.sandbox@))
}

pub open spec fn measured_ledger_lifecycle_tip_rule(
    state: &LedgerPosition, event: &LedgerPosition, matches: bool,
) -> bool {
    matches == ((state.seconds, state.source_sequence) == (event.seconds, event.source_sequence))
}

pub open spec fn measured_ledger_event_time_rule(
    seconds: u64, boundary_ms: u64, position: Option<LedgerBoundary>,
) -> bool {
    let millis = seconds as int * 1000;
    &&& (position.is_none() == (millis > u64::MAX as int))
    &&& (position matches Some(side) ==> {
        &&& ((side is Before) == (millis < boundary_ms as int))
        &&& ((side is At) == (millis == boundary_ms as int))
        &&& ((side is After) == (millis > boundary_ms as int))
    })
}

pub open spec fn measured_ledger_event_predecessor_rule(
    first: Option<(u64, u64)>, boundary_ms: u64, covered: bool,
) -> bool {
    covered == (first matches Some((revision, seconds)) &&
        (revision <= 1 || seconds as int * 1000 <= boundary_ms as int))
}

pub open spec fn measured_ledger_interval_clear_rule(legacy: bool, indexed: bool, clear: bool) -> bool {
    clear == !(legacy || indexed)
}

pub open spec fn measured_ledger_exact_coordinate_rule(observed: u64, expected: u64, same: bool) -> bool {
    same == (observed == expected)
}

pub open spec fn measured_ledger_event_reaches_rule(
    seconds: u64, boundary_ms: u64, search: LedgerEventSearch, reached: Option<bool>,
) -> bool {
    let millis = seconds as int * 1000;
    &&& (reached.is_none() == (millis > u64::MAX as int))
    &&& (reached matches Some(answer) ==> answer == match search {
        LedgerEventSearch::LocatePredecessor => millis <= boundary_ms as int,
        LedgerEventSearch::ReachEnd => millis >= boundary_ms as int,
    })
}

pub open spec fn measured_ledger_search_probe_rule(low: u64, high: u64, middle: Option<u64>) -> bool {
    &&& (middle.is_some() == (low < high))
    &&& (middle matches Some(probe) ==> {
        &&& low <= probe < high
        &&& 0 <= (high as int + low as int - 2 * (probe as int)) < 2
    })
}

pub open spec fn measured_ledger_search_next_rule(
    low: u64, middle: u64, high: u64, seconds: u64, start_ms: u64, next: Option<(u64, u64)>,
) -> bool {
    let millis = seconds as int * 1000;
    &&& (next.is_none() == (millis > u64::MAX as int))
    &&& (next matches Some((left, right)) ==> {
        &&& low <= left <= right <= high
        &&& (right as int - left as int) < (high as int - low as int)
        &&& (millis <= start_ms as int ==> left as int == middle as int + 1 && right == high)
        &&& (millis > start_ms as int ==> left == low && right == middle)
    })
}

pub open spec fn measured_ledger_scan_start_rule(low: u64, start: u64) -> bool {
    start >= 1 && (start == 1 || start as int == low as int - 1)
        && start as int >= low as int - 1
}

pub open spec fn measured_ledger_interval_bounds_rule(
    from_ms: u64, to_ms: u64, bounds: Option<(i64, i64, i64, i64)>,
) -> bool {
    &&& (bounds.is_some() == (from_ms as int <= i64::MAX as int && to_ms as int <= i64::MAX as int))
    &&& (bounds matches Some((from, to, first_second, end_second)) ==> {
        &&& from as int == from_ms as int
        &&& to as int == to_ms as int
        &&& 0 <= (from_ms as int - (first_second as int) * 1000) < 1000
        &&& 0 <= (to_ms as int - (end_second as int) * 1000) < 1000
    })
}

pub open spec fn measured_ledger_successor_rule(
    prior: &RetainedRevision<'_>, next: &LedgerRequest<'_>, revision: u64, accepted: bool,
) -> bool {
    accepted == (ledger_scope_identity(&prior.scope) == ledger_scope_identity(&next.scope)
        && revision as int == prior.revision as int + 1
        && prior.cutoff_ms <= next.cutoff_ms
        && ledger_correction_identity(next.correction) == ledger_correction_identity(Some(prior.key)))
}

pub open spec fn measured_ledger_body_action_rule<E>(
    failure: LedgerBodyFailure<E>, action: LedgerBodyAction<E>,
) -> bool {
    match failure {
        LedgerBodyFailure::Store(error) => action matches LedgerBodyAction::Refuse(retained) && retained == error,
        LedgerBodyFailure::Driver { confirmed_retry } => {
            &&& ((action is Retry) == confirmed_retry)
            &&& ((action is ResolveRetained) == !confirmed_retry)
        }
    }
}

pub open spec fn measured_ledger_schema_rule(
    version: Option<i64>, schema: Option<LedgerBatchSchema>,
) -> bool {
    &&& ((schema matches Some(LedgerBatchSchema::Fixed)) == (version == Some(1i64)))
    &&& ((schema matches Some(LedgerBatchSchema::Interval)) == (version == Some(2i64)))
}

pub open spec fn measured_ledger_window_seconds_rule(
    from_ms: u64, to_ms: u64, seconds: (i64, i64),
) -> bool {
    &&& 0 <= (from_ms as int - (seconds.0 as int) * 1000) < 1000
    &&& 0 <= (to_ms as int - (seconds.1 as int) * 1000) < 1000
}

}
