use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_ops::funding::FundingError;
use cma_sandbox_ops::funding_rules::*;

verus! {
pub fn check_failure_retry_rule(attempts: u32, delay: u64, now: u64) {
    let conflict = failure_retry(true, attempts, Some(delay), 0, now);
    assert(conflict.is_none());
    let reserved = failure_retry(false, u32::MAX, Some(120), 2, 7);
    assert(reserved == Some((u32::MAX, 127)));
    let first = failure_retry(false, 0, None, 2, 100);
    assert(first == Some((1, 104)));
    let capped = failure_retry(false, 32, None, 2, 100);
    assert(capped == Some((33, 162))); // checks failure_retry_rule with check_failure_retry_rule in funding_review::failure_retry_rule
}
pub fn check_sweep_allocation_rule(generation: u64, funded: u64, running: bool, disk: u32) {
    let result = sweep_allocation(generation, funded, SandboxStatus::Active, true, running, 300, 600, disk);
    assert(!result.running && result.cpu_millis == 0 && result.memory_mib == 0 && result.disk_gib == disk);
    let replaced = sweep_allocation(1, 1, SandboxStatus::Rotating, false, true, 100, 200, 10);
    assert(!replaced.should_fund); // checks sweep_allocation_rule with check_sweep_allocation_rule in funding_review::sweep_allocation_rule
    let refused = sweep_allocation(2, 1, SandboxStatus::Active, false, true, 100, 200, 10);
    assert(!refused.should_fund);
    let paid = sweep_allocation(1, 1, SandboxStatus::Active, true, true, 100, 200, 10);
    assert(paid.should_fund && paid.disk_gib == 10 && paid.cpu_millis == 0 && paid.memory_mib == 0);
}
pub fn check_sweep_deadline_rule(covered_until: u64, now: u64, stopped: bool) {
    let result = sweep_deadline(false, true, stopped, covered_until, now);
    assert(result ==> !stopped && covered_until > now);
    let result = sweep_deadline(false, true, false, 10, 9);
    assert(result);
    let result = sweep_deadline(true, true, false, 10, 9);
    assert(!result); // checks sweep_deadline_rule with check_sweep_deadline_rule in funding_review::sweep_deadline_rule
    let result = sweep_deadline(false, true, false, 10, 10);
    assert(!result);
}
pub fn check_evidence_backlog_rule(count: usize) {
    let result = evidence_backlog(count);
    assert(result ==> count >= 32);
    let refused = evidence_backlog(32);
    assert(refused); // checks evidence_backlog_rule with check_evidence_backlog_rule in funding_review::evidence_backlog_rule
    let accepted = evidence_backlog(31);
    assert(!accepted);
}
pub fn check_requote_rule(quote: bool, current: bool) {
    let result = requote(quote, current);
    assert(!result ==> quote && current);
    let result = requote(true, true);
    assert(!result);
    let result = requote(true, false);
    assert(result); // checks requote_rule with check_requote_rule in funding_review::requote_rule
}
pub fn check_unbilled_admission_rule(windows: usize, pending: bool) {
    let result = unbilled_admission(false, pending, windows);
    assert(result ==> !pending && windows == 0);
    let result = unbilled_admission(false, false, 0);
    assert(result);
    let result = unbilled_admission(false, false, 1);
    assert(!result); // checks unbilled_admission_rule with check_unbilled_admission_rule in funding_review::unbilled_admission_rule
}
pub fn check_evidence_header_rule(expected: Option<u64>, observed: u64, owner: &str) {
    let result = evidence_header(expected, observed, "sandbox", "owner", "sandbox", owner);
    assert(result ==> expected == Some(observed) && owner@ == "owner"@);
    let result = evidence_header(Some(33), 33, "sandbox", "owner", "sandbox", "owner");
    assert(result);
    let result = evidence_header(Some(33), 33, "sandbox", "owner", "sandbox", "foreign");
    assert(!result); // checks evidence_header_rule with check_evidence_header_rule in funding_review::evidence_header_rule
}
pub fn check_pre_enrollment_scan_rule(ended_at: u64, covered_from: u64, acknowledged: u64) {
    let result = pre_enrollment_scan(acknowledged, ended_at, covered_from);
    assert(result ==> acknowledged == 0 && ended_at < covered_from);
    let result = pre_enrollment_scan(0, 9, 10);
    assert(result);
    let result = pre_enrollment_scan(1, 9, 10);
    assert(!result); // checks pre_enrollment_scan_rule with check_pre_enrollment_scan_rule in funding_review::pre_enrollment_scan_rule
}
pub fn check_acknowledged_interval_rule(ended_at: u64, until: u64) {
    let result = acknowledged_interval(ended_at, until);
    assert(result ==> ended_at <= until);
    let result = acknowledged_interval(10, 10);
    assert(result);
    let result = acknowledged_interval(11, 10);
    assert(!result); // checks acknowledged_interval_rule with check_acknowledged_interval_rule in funding_review::acknowledged_interval_rule
}
pub fn check_missing_retry_extension_rule(current: u64, due: u64, new_due: u64) {
    let result = missing_retry_extension(current, current, due, new_due);
    assert(result.is_some() && result.unwrap() >= due && result.unwrap() >= new_due);
    let result = missing_retry_extension(1, 2, 4, 9);
    assert(result.is_none());
    let result = missing_retry_extension(2, 2, 9, 4);
    assert(result == Some(9)); // checks missing_retry_extension_rule with check_missing_retry_extension_rule in funding_review::missing_retry_extension_rule
}
pub fn check_missing_unresolved_rule(windows: usize, pending: bool) {
    let result = missing_unresolved(windows, pending);
    assert(!result ==> !pending && windows == 0);
    let result = missing_unresolved(0, false);
    assert(!result);
    let result = missing_unresolved(0, true);
    assert(result); // checks missing_unresolved_rule with check_missing_unresolved_rule in funding_review::missing_unresolved_rule
}
pub fn check_elapsed_usage_rule(start: u64, end: u64) {
    let result = elapsed_usage(start, end);
    assert(result.is_some() ==> result.unwrap() as int == end as int - start as int);
    let result = elapsed_usage(10, 40);
    assert(result == Some(30));
    let result = elapsed_usage(10, 9);
    assert(result.is_none()); // checks elapsed_usage_rule with check_elapsed_usage_rule in funding_review::elapsed_usage_rule
}

pub fn check_funding_generation_seed_rule() {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("owner");
        reveal_strlit("retained");
        reveal_strlit("");
        reveal_strlit(":initial");
    }
    let initial = funding_generation_seed("sandbox", "owner", None, 9);
    assert(initial.sandbox@ == "sandbox"@ && initial.owner@ == "owner"@);
    assert(initial.operation_prefix@ == "sandbox"@ && initial.operation_suffix@ == ":initial"@);
    assert(initial.generation == 9 && initial.slot == 0);
    assert(initial.fence == 1); // checks funding_generation_seed_rule with check_funding_generation_seed_rule in funding_reconciliation::funding_identity_uses_the_originating_lease_or_initial_fallback
    let retained = funding_generation_seed("sandbox", "owner", Some(("retained", 7)), 9);
    assert(retained.operation_prefix@ == "retained"@ && retained.operation_suffix@ == ""@ && retained.fence == 7);
}

pub fn check_maximum_funding_allocation_rule() {
    let with_home = maximum_funding_allocation(1000, 2048, Some(64));
    assert(with_home == (true, 1000, 2048, 64));
    let without_home = maximum_funding_allocation(1000, 2048, None);
    assert(without_home == (true, 1000, 2048, 0)); // checks maximum_funding_allocation_rule with check_maximum_funding_allocation_rule in funding_reconciliation::funding_identity_uses_the_originating_lease_or_initial_fallback
}

pub fn check_funding_reset_rule() {
    let inconsistent = funding_reset(Some(4), false, true, 0);
    assert(inconsistent == Some(false)); // checks funding_reset_rule with check_funding_reset_rule in funding_contracts::funding_reset_rule
    let current = funding_reset(Some(4), true, false, 0);
    assert(current == Some(false));
    let retained = funding_reset(Some(4), false, false, 1);
    assert(retained == Some(false));
    let empty = funding_reset(Some(4), false, false, 0);
    assert(empty == Some(true));
    let billed = funding_reset(None, false, false, 0);
    assert(billed.is_none());
}

pub fn check_funding_observed_advance_rule() {
    let expired = funding_observed_advance(4, 5, Some(100), 100, 0);
    assert(expired == GenerationAdvance::Advance); // checks funding_observed_advance_rule with check_funding_observed_advance_rule in funding_contracts::funding_observed_advance_rule
    let live = funding_observed_advance(4, 5, Some(101), 100, 0);
    assert(live == GenerationAdvance::Retained);
    let retained = funding_observed_advance(4, 5, Some(100), 100, 1);
    assert(retained == GenerationAdvance::Retained);
    let skipped = funding_observed_advance(4, 6, None, 100, 0);
    assert(skipped == GenerationAdvance::NonConsecutive);
    let overflow = funding_observed_advance(u64::MAX, 5, None, 100, 0);
    assert(overflow == GenerationAdvance::Overflow);
}

pub fn check_funding_observed_current_rule() {
    let current = Some(CurrentFundingWindow { generation: 4, until: 130, capacity: (10, 20, 3) });
    let renewal = funding_observed_current(4, (10, 20, 3), current, 100);
    assert(renewal == Some(CurrentCoverage::Renew)); // checks funding_observed_current_rule with check_funding_observed_current_rule in funding_contracts::funding_observed_current_rule
    let foreign = funding_observed_current(5, (10, 20, 3), current, 100);
    assert(foreign.is_none());
    let oversized = funding_observed_current(4, (10, 20, 4), current, 130);
    assert(oversized == Some(CurrentCoverage::AllocationExceeded));
    let expired = funding_observed_current(4, (10, 20, 3), current, 130);
    assert(expired == Some(CurrentCoverage::Expired));
    let sufficient = funding_observed_current(4, (10, 20, 3), current, 99);
    assert(sufficient == Some(CurrentCoverage::Sufficient));
}

pub fn check_funding_observed_quote_rule() {
    let quote = funding_observed_quote(
        QuoteSubject { owner: "o", sandbox: "s", allocation: (true, 10, 20, 3) },
        QuoteSubject { owner: "o", sandbox: "s", allocation: (false, 10, 20, 3) },
        101,
        100,
    );
    assert(!quote); // checks funding_observed_quote_rule with check_funding_observed_quote_rule in funding_contracts::funding_observed_quote_rule
    let matched = funding_observed_quote(
        QuoteSubject { owner: "o", sandbox: "s", allocation: (true, 10, 20, 3) },
        QuoteSubject { owner: "o", sandbox: "s", allocation: (true, 10, 20, 3) },
        101,
        100,
    );
    assert(matched);
    let expired = funding_observed_quote(
        QuoteSubject { owner: "o", sandbox: "s", allocation: (true, 10, 20, 3) },
        QuoteSubject { owner: "o", sandbox: "s", allocation: (true, 10, 20, 3) },
        100,
        100,
    );
    assert(!expired);
}

pub fn check_funding_operation_seed_rule() {
    proof { reveal_with_fuel(funding_byte_sum, 3); }
    let empty = funding_operation_seed(&[]);
    assert(empty == 0);
    let bytes = &[0xc3u8, 0xa9u8];
    assert(bytes@[0] == 195 && bytes@[1] == 169);
    let full = funding_operation_seed(bytes);
    assert(full == 364); // checks funding_operation_seed_rule with check_funding_operation_seed_rule in funding_review::funding_operation_seed_rule
}

pub fn check_funding_provider_failure_retry_rule(message: String) {
    proof { reveal_with_fuel(funding_byte_sum, 3); }
    let bytes = &[0xc3u8, 0xa9u8];
    assert(bytes@[0] == 195 && bytes@[1] == 169);
    let conflict = funding_provider_failure_retry(&FundingError::Conflict, bytes, 0, 100);
    assert(conflict.is_none());
    let ordinary = funding_provider_failure_retry(&FundingError::Retryable(message), bytes, 0, 100);
    assert(ordinary == Some((1, 103)));
    let rate_limited = funding_provider_failure_retry(&FundingError::RateLimited(0), bytes, 0, 100);
    assert(rate_limited == Some((1, 100))); // checks funding_provider_failure_retry_rule with check_funding_provider_failure_retry_rule in funding_review::funding_provider_failure_retry_rule
}

pub fn check_funding_missing_sandbox_rule() {
    let missing = reconcile_missing_sandbox(90);
    assert(missing.stopped && missing.retained_disk_gib == 0 && missing.retry_at == 150);
    let overflow = reconcile_missing_sandbox(u64::MAX - 1);
    assert(overflow.retry_at == u64::MAX); // checks funding_missing_sandbox_rule with check_funding_missing_sandbox_rule in funding_review::funding_missing_sandbox_rule
}

pub fn check_funding_missing_lookup_rule() {
    let ordinary = missing_lookup_failure(&FundingError::NotFound, 3, 700, 100);
    assert(ordinary == (4, 700));
    let rate_limited = missing_lookup_failure(&FundingError::RateLimited(120), u32::MAX, 700, 100);
    assert(rate_limited == (u32::MAX, 220)); // checks funding_missing_lookup_rule with check_funding_missing_lookup_rule in funding_review::funding_missing_lookup_rule
}

pub fn check_funding_scan_cursor_rule() {
    let scanned = funding_scan_cursor(6, 7);
    assert(scanned == 7);
    let acknowledged = funding_scan_cursor(8, 7);
    assert(acknowledged == 8); // checks funding_scan_cursor_rule with check_funding_scan_cursor_rule in funding_review::funding_scan_cursor_rule
}

pub fn check_funding_scan_row_rule() {
    let later = funding_scan_row(7, 8);
    assert(later);
    let duplicate = funding_scan_row(7, 7);
    assert(!duplicate); // checks funding_scan_row_rule with check_funding_scan_row_rule in funding_review::funding_scan_row_rule
}

pub fn check_funding_ack_cursor_rule() {
    let earlier = &[(7u64, 89u64), (8, 90), (9, 91)];
    assert(earlier@[1] == (8u64, 90u64) && earlier@[2] == (9u64, 91u64));
    let selected = funding_ack_cursor(earlier, 90, 6);
    assert(selected == 8); // checks funding_ack_cursor_rule with check_funding_ack_cursor_rule in funding_review::funding_ack_cursor_rule
    let retained = funding_ack_cursor(earlier, 88, 6);
    assert(retained == 6);
}

pub fn check_funding_history_prefix_rule() {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("owner");
        reveal_strlit("foreign");
    }
    let rows = &[
        FundingHistoryRow { revision: 2, ended_at: 8, sandbox: "sandbox", owner: "owner" },
        FundingHistoryRow { revision: 99, ended_at: 10, sandbox: "foreign", owner: "owner" },
    ];
    assert(rows@[0].revision == 2 && rows@[0].ended_at == 8);
    assert(rows@[0].sandbox@ == "sandbox"@ && rows@[0].owner@ == "owner"@);
    assert(rows@[1].revision == 99 && rows@[1].ended_at == 10);
    let scanned = funding_history_prefix(0, 1, 10, "sandbox", "owner", rows);
    assert(scanned == Some(2)); // checks funding_history_prefix_rule with check_funding_history_prefix_rule in funding_review::funding_history_prefix_rule
    let already_started = funding_history_prefix(1, 1, 11, "sandbox", "owner", rows);
    assert(already_started == Some(1));
    let gap = funding_history_prefix(0, 1, 11, "sandbox", "owner", rows);
    assert(gap.is_none());
}

pub fn check_funding_interval_prefix_rule() {
    use FundingIntervalRefusal::*;
    let bounds = FundingIntervalBounds {
        sandbox: "s", owner: "o", from: 5, until: 10, now: 11, capacity: (1, 1, 1),
    };
    let empty: &[FundingIntervalRow<'_>] = &[];
    proof {
        reveal_with_fuel(funding_interval_suffix, 3);
        reveal_strlit("s");
        reveal_strlit("o");
    }
    let overflow = funding_interval_prefix(empty, u64::MAX, bounds);
    assert(overflow == Err(RevisionOverflow));
    let incomplete = funding_interval_prefix(empty, 0, bounds);
    assert(incomplete == Ok(None));
    let rows = &[FundingIntervalRow {
        identity: FundingHistoryRow { revision: 1, ended_at: 10, sandbox: "s", owner: "o" },
        started_at: 5, capacity: (1, 1, 1), measured_quantity: (5, 5, 5, 5),
        calculated_quantity: Some((5, 5, 5, 5)),
    }];
    assert(rows@[0].started_at == 5 && rows@[0].identity.ended_at == 10
        && rows@[0].identity.revision == 1);
    assert(rows@[0].identity.sandbox@ == "s"@ && rows@[0].identity.owner@ == "o"@);
    assert(rows@[0].capacity == (1, 1, 1) && rows@[0].calculated_quantity == Some(rows@[0].measured_quantity));
    let complete = funding_interval_prefix(rows, 0, bounds);
    assert(match complete { Ok(Some(indices)) => indices@ =~= seq![0usize], _ => false }); // checks funding_interval_prefix_rule with check_funding_interval_prefix_rule in funding_review::funding_interval_prefix_rule
}

pub fn check_funding_evidence_action_rule() {
    let at_cutoff = funding_evidence_action(130, 130, false);
    assert(at_cutoff == FundingEvidenceAction::Freeze); // checks funding_evidence_action_rule with check_funding_evidence_action_rule in funding_review::funding_evidence_action_rule
    let early = funding_evidence_action(130, 129, true);
    assert(early == FundingEvidenceAction::Wait);
    let frozen = funding_evidence_action(130, 130, true);
    assert(frozen == FundingEvidenceAction::AlreadyFrozen);
}

pub fn check_funding_sweep_due_rule() {
    let enrolled = funding_sweep_due(None);
    assert(enrolled);
    let excluded = funding_sweep_due(Some(7));
    assert(!excluded); // checks funding_sweep_due_rule with check_funding_sweep_due_rule in funding_review::funding_sweep_due_rule
}

pub fn check_funding_continue_evidence_rule(message: String) {
    let unavailable = funding_continue_evidence(&FundingError::Retryable(message));
    assert(unavailable);
    let stale = funding_continue_evidence(&FundingError::Conflict);
    assert(!stale); // checks funding_continue_evidence_rule with check_funding_continue_evidence_rule in funding_review::funding_continue_evidence_rule
}

pub fn check_funding_sweep_retry_rule() {
    let regular = funding_sweep_retry(17);
    assert(regular == 22); // checks funding_sweep_retry_rule with check_funding_sweep_retry_rule in funding_review::funding_sweep_retry_rule
    let capped = funding_sweep_retry(u64::MAX - 3);
    assert(capped == u64::MAX);
}

pub fn check_confirmed_funding_rule() {
    let funded = confirmed_funding(7, Some(6), Some(30));
    assert(match funded { ConfirmedFunding::Inspect { until } => until == 30, _ => false });
    let excluded = confirmed_funding(7, Some(7), None);
    assert(excluded is Unbilled); // checks confirmed_funding_rule with check_confirmed_funding_rule in funding_review::confirmed_funding_rule
    let missing = confirmed_funding(7, Some(6), None);
    assert(missing is Missing);
}

pub fn check_funding_coverage_effect_rule() {
    let live = funding_coverage_effect(9, 20, 10, 7, true);
    assert(live is PublishDeadline);
    let expired = funding_coverage_effect(9, 20, 10, 8, true);
    assert(expired is Expired); // checks funding_coverage_effect_rule with check_funding_coverage_effect_rule in funding_review::funding_coverage_effect_rule
    let unbound = funding_coverage_effect(9, 20, 10, 7, false);
    assert(unbound is Current);
}

pub fn check_funding_settle_rule() {
    let active = funding_settle(Completion::Current, None);
    assert(active);
    let excluded = funding_settle(Completion::Current, Some(1));
    assert(!excluded); // checks funding_settle_rule with check_funding_settle_rule in funding_review::funding_settle_rule
    let stale = funding_settle(Completion::Stale, None);
    assert(!stale);
}

pub fn check_funding_count_completed_rule() {
    let success = funding_count_completed(3, true);
    assert(success == 4);
    let deferred = funding_count_completed(3, false);
    assert(deferred == 3); // checks funding_count_completed_rule with check_funding_count_completed_rule in funding_review::funding_count_completed_rule
    let limit = funding_count_completed(usize::MAX, true);
    assert(limit == usize::MAX);
}

pub fn check_funding_checkpoint_rule(retained: usize) {
    let observed = funding_checkpoint_required(retained);
    assert(observed ==> retained > 0);
    let first = funding_checkpoint_required(1);
    assert(first); // checks funding_checkpoint_rule with check_funding_checkpoint_rule in funding_review::funding_checkpoint_rule
    let empty = funding_checkpoint_required(0);
    assert(!empty);
}
}
