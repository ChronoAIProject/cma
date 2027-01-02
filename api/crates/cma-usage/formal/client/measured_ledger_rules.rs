use cma_usage::measured_index_backfill_rules::IndexedBackfillCommit;
use cma_usage::measured_ledger_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_ledger_period_bounds() {
    let request = PeriodBounds { from_ms: 1000, to_ms: 3000, cutoff_ms: 3000 };
    let early = PeriodBounds { from_ms: 1000, to_ms: 3000, cutoff_ms: 2999 };
    let exact = measured_ledger_period_bounds(&request, 2, Some(2), 96);
    let latest = measured_ledger_period_bounds(&request, 96, None, 96);
    let mismatched = measured_ledger_period_bounds(&request, 2, Some(1), 96);
    let empty = measured_ledger_period_bounds(&request, 0, None, 96);
    let excess = measured_ledger_period_bounds(&request, 97, None, 96);
    let past_cutoff = measured_ledger_period_bounds(&early, 2, None, 96);
    assert(exact && latest && !mismatched && !empty && !excess && !past_cutoff); // checks measured_ledger_period_bounds_rule as measured_ledger_period_bounds with measured_ledger_rules::check_ledger_period_bounds in measured_ledger_rules::check_ledger_period_bounds
}

pub fn check_ledger_period_window() {
    let scope = PeriodWindow { owner: "owner", sandbox: "sandbox", from_ms: 2000, to_ms: 3000 };
    let same = measured_ledger_period_window("owner", "sandbox", 2000, 3000, &scope);
    let wrong_owner = measured_ledger_period_window("other", "sandbox", 2000, 3000, &scope);
    let wrong_sandbox = measured_ledger_period_window("owner", "other", 2000, 3000, &scope);
    let gap = measured_ledger_period_window("owner", "sandbox", 1999, 3000, &scope);
    let outside = measured_ledger_period_window("owner", "sandbox", 2000, 2999, &scope);
    proof {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("other");
    }
    assert(same == Some(3000u64) && wrong_owner.is_none() && wrong_sandbox.is_none() // checks measured_ledger_period_window_rule as measured_ledger_period_window with measured_ledger_rules::check_ledger_period_window in measured_ledger_rules::check_ledger_period_window
        && gap.is_none() && outside.is_none());
}

pub fn check_ledger_period_selection() {
    let observed = PeriodSelection { revision: 2, evidence_id: "retained", digest: "digest" };
    let wrong_id = PeriodSelection { revision: 2, evidence_id: "foreign", digest: "digest" };
    let wrong_digest = PeriodSelection { revision: 2, evidence_id: "retained", digest: "foreign" };
    let wrong_revision = PeriodSelection { revision: 1, evidence_id: "retained", digest: "digest" };
    let exact = measured_ledger_period_selection(&observed, 3000, 3000, Some(&observed));
    let latest = measured_ledger_period_selection(&observed, 3000, 3000, None);
    let future = measured_ledger_period_selection(&observed, 3001, 3000, None);
    let foreign = measured_ledger_period_selection(&observed, 3000, 3000, Some(&wrong_id));
    let changed = measured_ledger_period_selection(&observed, 3000, 3000, Some(&wrong_digest));
    let stale = measured_ledger_period_selection(&observed, 3000, 3000, Some(&wrong_revision));
    proof {
        reveal_strlit("retained");
        reveal_strlit("digest");
        reveal_strlit("foreign");
    }
    assert(exact && latest && !future && !foreign && !changed && !stale); // checks measured_ledger_period_selection_rule as measured_ledger_period_selection with measured_ledger_rules::check_ledger_period_selection in measured_ledger_rules::check_ledger_period_selection
}

pub fn check_ledger_append_admission() {
    let initial = measured_ledger_append_admission(None, 1, 0, 128);
    let next = measured_ledger_append_admission(Some(7), 8, 127, 128);
    let skipped = measured_ledger_append_admission(Some(7), 9, 127, 128);
    let full = measured_ledger_append_admission(Some(7), 8, 128, 128);
    let overflow = measured_ledger_append_admission(Some(u64::MAX), 0, 127, 128);
    assert(initial && next && !skipped && !full && !overflow); // checks measured_ledger_append_admission_rule as measured_ledger_append_admission with measured_ledger_rules::check_ledger_append_admission in measured_ledger_rules::check_ledger_append_admission
}

pub fn check_ledger_interval_claim() {
    let matched = measured_ledger_interval_claim(1, false);
    let inserted = measured_ledger_interval_claim(0, true);
    let missed = measured_ledger_interval_claim(0, false);
    let excess = measured_ledger_interval_claim(2, false);
    assert(matched && inserted && !missed && !excess); // checks measured_ledger_interval_claim_rule as measured_ledger_interval_claim with measured_ledger_rules::check_ledger_interval_claim in measured_ledger_rules::check_ledger_interval_claim
}

pub fn check_ledger_commit_action() {
    let committed = measured_ledger_commit_action(IndexedBackfillCommit::Committed);
    let retry = measured_ledger_commit_action(IndexedBackfillCommit::Retry);
    let unknown = measured_ledger_commit_action(IndexedBackfillCommit::Unknown);
    let failed = measured_ledger_commit_action(IndexedBackfillCommit::Failed);
    assert(committed is Return && retry is Retry && unknown is ResolveRetained && failed is Unavailable); // checks measured_ledger_commit_action_rule as measured_ledger_commit_action with measured_ledger_rules::check_ledger_commit_action in measured_ledger_rules::check_ledger_commit_action
}

pub fn check_ledger_correction_key() {
    let original = CorrectionKey { evidence_id: "same", digest: "a" };
    let changed = CorrectionKey { evidence_id: "same", digest: "b" };
    let same = measured_ledger_correction_key(Some(original), Some(original));
    let replaced = measured_ledger_correction_key(Some(original), Some(changed));
    let absent = measured_ledger_correction_key(Some(original), None);
    let base = measured_ledger_correction_key(None, None);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(same && !replaced && !absent && base); // checks measured_ledger_correction_key_rule as measured_ledger_correction_key with measured_ledger_rules::check_ledger_correction_key in measured_ledger_rules::check_ledger_correction_key
}

pub fn check_ledger_scope() {
    let original = LedgerScope {
        owner: "owner", sandbox: "sandbox", window: "window",
        from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
    };
    let changed = LedgerScope {
        owner: "owner", sandbox: "sandbox", window: "window",
        from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 4,
    };
    let exact = measured_ledger_scope(&original, &original);
    let repriced = measured_ledger_scope(&original, &changed);
    assert(exact && !repriced); // checks measured_ledger_scope_rule as measured_ledger_scope with measured_ledger_rules::check_ledger_scope in measured_ledger_rules::check_ledger_scope
}

pub fn check_ledger_request() {
    let scope = LedgerScope {
        owner: "owner", sandbox: "sandbox", window: "window",
        from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
    };
    let original = LedgerRequest { scope, cutoff_ms: 3000, correction: None };
    let changed = LedgerRequest {
        scope: LedgerScope {
            owner: "owner", sandbox: "sandbox", window: "window",
            from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
        },
        cutoff_ms: 3001,
        correction: None,
    };
    let exact = measured_ledger_request(&original, &original);
    let later = measured_ledger_request(&original, &changed);
    assert(exact && !later); // checks measured_ledger_request_rule as measured_ledger_request with measured_ledger_rules::check_ledger_request in measured_ledger_rules::check_ledger_request
}

pub fn check_ledger_history_row() {
    let last = measured_ledger_history_row(Some(2), 2, 127, 128);
    let max = measured_ledger_history_row(Some(2), 2, 128, 128);
    let other = measured_ledger_history_row(Some(1), 2, 127, 128);
    let absent = measured_ledger_history_row(None, 2, 127, 128);
    assert(last && !max && !other && !absent); // checks measured_ledger_history_row_rule as measured_ledger_history_row with measured_ledger_rules::check_ledger_history_row in measured_ledger_rules::check_ledger_history_row
}

pub fn check_ledger_history_bytes() {
    let exact = measured_ledger_history_bytes(6, 4, 10);
    let too_large = measured_ledger_history_bytes(6, 5, 10);
    let overflow = measured_ledger_history_bytes(usize::MAX, 1, usize::MAX);
    assert(exact == Some(10usize) && too_large.is_none() && overflow.is_none()); // checks measured_ledger_history_bytes_rule as measured_ledger_history_bytes with measured_ledger_rules::check_ledger_history_bytes in measured_ledger_rules::check_ledger_history_bytes
}

pub fn check_ledger_lifecycle_identity() {
    let subject = LedgerSubject { owner: "owner", sandbox: "sandbox" };
    let foreign = LedgerSubject { owner: "other", sandbox: "sandbox" };
    let head = measured_ledger_lifecycle_identity(&subject, &subject, None, 1);
    let no_revision = measured_ledger_lifecycle_identity(&subject, &subject, None, 0);
    let right = measured_ledger_lifecycle_identity(&subject, &subject, Some(4), 4);
    let wrong = measured_ledger_lifecycle_identity(&subject, &subject, Some(4), 5);
    let wrong_owner = measured_ledger_lifecycle_identity(&subject, &foreign, Some(4), 4);
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    assert(head && !no_revision && right && !wrong && !wrong_owner); // checks measured_ledger_lifecycle_identity_rule as measured_ledger_lifecycle_identity with measured_ledger_rules::check_ledger_lifecycle_identity in measured_ledger_rules::check_ledger_lifecycle_identity
}

pub fn check_ledger_lifecycle_tip() {
    let head = LedgerPosition { seconds: 100, source_sequence: 9 };
    let changed_time = LedgerPosition { seconds: 99, source_sequence: 9 };
    let changed_sequence = LedgerPosition { seconds: 100, source_sequence: 8 };
    let exact = measured_ledger_lifecycle_tip(&head, &head);
    let time = measured_ledger_lifecycle_tip(&head, &changed_time);
    let sequence = measured_ledger_lifecycle_tip(&head, &changed_sequence);
    assert(exact && !time && !sequence); // checks measured_ledger_lifecycle_tip_rule as measured_ledger_lifecycle_tip with measured_ledger_rules::check_ledger_lifecycle_tip in measured_ledger_rules::check_ledger_lifecycle_tip
}

pub fn check_ledger_event_time() {
    let before = measured_ledger_event_time(7, 7001);
    let at = measured_ledger_event_time(7, 7000);
    let after = measured_ledger_event_time(7, 6999);
    let overflow = measured_ledger_event_time(18446744073709552, u64::MAX);
    assert(before matches Some(LedgerBoundary::Before) && at matches Some(LedgerBoundary::At) // checks measured_ledger_event_time_rule as measured_ledger_event_time with measured_ledger_rules::check_ledger_event_time in measured_ledger_rules::check_ledger_event_time
        && after matches Some(LedgerBoundary::After) && overflow.is_none());
}

pub fn check_ledger_event_predecessor() {
    let first = measured_ledger_event_predecessor(Some((1, 100)), 2000);
    let equal = measured_ledger_event_predecessor(Some((2, 2)), 2000);
    let late = measured_ledger_event_predecessor(Some((2, 3)), 2000);
    let overflow = measured_ledger_event_predecessor(Some((2, 18446744073709552)), u64::MAX);
    let absent = measured_ledger_event_predecessor(None, 2000);
    assert(first && equal && !late && !overflow && !absent); // checks measured_ledger_event_predecessor_rule as measured_ledger_event_predecessor with measured_ledger_rules::check_ledger_event_predecessor in measured_ledger_rules::check_ledger_event_predecessor
}

pub fn check_ledger_interval_clear() {
    let empty = measured_ledger_interval_clear(false, false);
    let legacy = measured_ledger_interval_clear(true, false);
    let indexed = measured_ledger_interval_clear(false, true);
    let both = measured_ledger_interval_clear(true, true);
    assert(empty && !legacy && !indexed && !both); // checks measured_ledger_interval_clear_rule as measured_ledger_interval_clear with measured_ledger_rules::check_ledger_interval_clear in measured_ledger_rules::check_ledger_interval_clear
}

pub fn check_ledger_exact_coordinate() {
    let same = measured_ledger_exact_coordinate(7, 7);
    let previous = measured_ledger_exact_coordinate(6, 7);
    let higher = measured_ledger_exact_coordinate(8, 7);
    assert(same && !previous && !higher); // checks measured_ledger_exact_coordinate_rule as measured_ledger_exact_coordinate with measured_ledger_rules::check_ledger_exact_coordinate in measured_ledger_rules::check_ledger_exact_coordinate
}

pub fn check_ledger_event_reaches() {
    let before = measured_ledger_event_reaches(7, 7001, LedgerEventSearch::LocatePredecessor);
    let at = measured_ledger_event_reaches(7, 7000, LedgerEventSearch::LocatePredecessor);
    let after = measured_ledger_event_reaches(7, 6999, LedgerEventSearch::LocatePredecessor);
    let not_end = measured_ledger_event_reaches(7, 7001, LedgerEventSearch::ReachEnd);
    let reached = measured_ledger_event_reaches(7, 7000, LedgerEventSearch::ReachEnd);
    let overflow = measured_ledger_event_reaches(18446744073709552, u64::MAX, LedgerEventSearch::ReachEnd);
    assert(before == Some(true) && at == Some(true) && after == Some(false) // checks measured_ledger_event_reaches_rule as measured_ledger_event_reaches with measured_ledger_rules::check_ledger_event_reaches in measured_ledger_rules::check_ledger_event_reaches
        && not_end == Some(false) && reached == Some(true) && overflow.is_none());
}

pub fn check_ledger_search_probe() {
    let odd = measured_ledger_search_probe(2, 7);
    let near_max = measured_ledger_search_probe(u64::MAX - 1, u64::MAX);
    let closed = measured_ledger_search_probe(7, 7);
    assert(odd == Some(4u64) && near_max == Some(18446744073709551614u64) && closed.is_none()); // checks measured_ledger_search_probe_rule as measured_ledger_search_probe with measured_ledger_rules::check_ledger_search_probe in measured_ledger_rules::check_ledger_search_probe
}

pub fn check_ledger_search_next() {
    let at = measured_ledger_search_next(2, 4, 7, 10, 10000);
    let after = measured_ledger_search_next(2, 4, 7, 11, 10000);
    let overflow = measured_ledger_search_next(2, 4, 7, 18446744073709552, u64::MAX);
    assert(at == Some((5u64, 7u64)) && after == Some((2u64, 4u64)) && overflow.is_none()); // checks measured_ledger_search_next_rule as measured_ledger_search_next with measured_ledger_rules::check_ledger_search_next in measured_ledger_rules::check_ledger_search_next
}

pub fn check_ledger_scan_start() {
    let empty = measured_ledger_scan_start(0);
    let initial = measured_ledger_scan_start(1);
    let near = measured_ledger_scan_start(2);
    let later = measured_ledger_scan_start(8);
    assert(empty == 1 && initial == 1 && near == 1 && later == 7); // checks measured_ledger_scan_start_rule as measured_ledger_scan_start with measured_ledger_rules::check_ledger_scan_start in measured_ledger_rules::check_ledger_scan_start
}

pub fn check_ledger_interval_bounds() {
    let bounds = measured_ledger_interval_bounds(1999, 3001);
    let too_high = measured_ledger_interval_bounds(1, i64::MAX as u64 + 1);
    let maximum = measured_ledger_interval_bounds(0, i64::MAX as u64);
    assert(bounds == Some((1999i64, 3001i64, 1i64, 3i64)) // checks measured_ledger_interval_bounds_rule as measured_ledger_interval_bounds with measured_ledger_rules::check_ledger_interval_bounds in measured_ledger_rules::check_ledger_interval_bounds
        && too_high.is_none() && maximum == Some((0i64, i64::MAX, 0i64, 9223372036854775i64)));
}

pub fn check_ledger_successor() {
    let prior = RetainedRevision {
        scope: LedgerScope {
            owner: "owner", sandbox: "sandbox", window: "window",
            from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
        },
        cutoff_ms: 3000,
        revision: 7,
        key: CorrectionKey { evidence_id: "ref", digest: "sha" },
    };
    let next = LedgerRequest {
        scope: LedgerScope {
            owner: "owner", sandbox: "sandbox", window: "window",
            from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
        },
        cutoff_ms: 3000,
        correction: Some(CorrectionKey { evidence_id: "ref", digest: "sha" }),
    };
    let old = LedgerRequest {
        scope: LedgerScope {
            owner: "owner", sandbox: "sandbox", window: "window",
            from_ms: 1000, to_ms: 2000, rate_card: "price", rate_card_version: 3,
        },
        cutoff_ms: 2999,
        correction: Some(CorrectionKey { evidence_id: "ref", digest: "sha" }),
    };
    let exact = measured_ledger_successor(&prior, &next, 8);
    let skipped = measured_ledger_successor(&prior, &next, 9);
    let regressed = measured_ledger_successor(&prior, &old, 8);
    assert(exact && !skipped && !regressed); // checks measured_ledger_successor_rule as measured_ledger_successor with measured_ledger_rules::check_ledger_successor in measured_ledger_rules::check_ledger_successor
}

pub fn check_ledger_body_action() {
    let store = measured_ledger_body_action(LedgerBodyFailure::Store(17u64));
    let retry = measured_ledger_body_action::<u64>(LedgerBodyFailure::Driver { confirmed_retry: true });
    let unresolved = measured_ledger_body_action::<u64>(LedgerBodyFailure::Driver { confirmed_retry: false });
    assert(store matches LedgerBodyAction::Refuse(error) && error == 17 && retry is Retry // checks measured_ledger_body_action_rule as measured_ledger_body_action with measured_ledger_rules::check_ledger_body_action in measured_ledger_rules::check_ledger_body_action
        && unresolved is ResolveRetained);
}

pub fn check_ledger_schema() {
    let fixed = measured_ledger_schema(Some(1));
    let interval = measured_ledger_schema(Some(2));
    let missing = measured_ledger_schema(None);
    let newer = measured_ledger_schema(Some(3));
    assert(fixed matches Some(LedgerBatchSchema::Fixed) && interval matches Some(LedgerBatchSchema::Interval) // checks measured_ledger_schema_rule as measured_ledger_schema with measured_ledger_rules::check_ledger_schema in measured_ledger_rules::check_ledger_schema
        && missing.is_none() && newer.is_none());
}

pub fn check_ledger_window_seconds() {
    let partial = measured_ledger_window_seconds(1999, 3001);
    let full = measured_ledger_window_seconds(0, u64::MAX);
    assert(partial == (1i64, 3i64) && full == (0i64, 18446744073709551i64)); // checks measured_ledger_window_seconds_rule as measured_ledger_window_seconds with measured_ledger_rules::check_ledger_window_seconds in measured_ledger_rules::check_ledger_window_seconds
}

}
