use cma_gateway::binding_diagnostic_rules::*;
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_diagnostic_timestamps(first: &[u8], retry: Option<&[u8]>) {
    let actual = timestamps_allowed(first, retry);
    let limit: &[u8] = &[b'x'; 64];
    let excess: &[u8] = &[b'x'; 65];
    let last = timestamps_allowed(limit, Some(limit));
    let observation = timestamps_allowed(excess, None);
    let hold = timestamps_allowed(limit, Some(excess));
    let ghost bounded = match retry {
        None => first.len() <= 64,
        Some(value) => first.len() <= 64 && value.len() <= 64,
    };
    assert(actual == bounded && last && !observation && !hold); // checks diagnostic_timestamps_rule with diagnostics_cases::check_diagnostic_timestamps in binding_diagnostics::diagnostic_timestamps_reject_overlong_observation_and_hold_fields
}

pub fn check_peer_relay_url_allowed(parts: PeerUrlParts) {
    let actual = peer_relay_url_allowed(parts);
    let plain = PeerUrlParts {
        scheme: "http", host: true, username: "", password: false, query: false,
        fragment: false, path: "/",
    };
    let valid = peer_relay_url_allowed(plain);
    let secure = peer_relay_url_allowed(PeerUrlParts { scheme: "https", ..plain });
    let absent = peer_relay_url_allowed(PeerUrlParts { host: false, ..plain });
    let query = peer_relay_url_allowed(PeerUrlParts { query: true, ..plain });
    proof {
        reveal_strlit("http");
        reveal_strlit("https");
        reveal_strlit("");
        reveal_strlit("/");
    }
    assert((actual ==> (parts.host && parts.path@ == "/"@ && !parts.query && !parts.fragment)) && valid && secure && !absent && !query); // checks peer_relay_url_allowed_rule with diagnostics_cases::check_peer_relay_url_allowed in binding_diagnostics::diagnostic_peer_url_requires_a_plain_http_origin
}

pub fn check_peer_request_allowed(ready: bool, method: &str, query: bool, headers: usize) {
    let actual = peer_request_allowed(ready, method, query, headers);
    let allowed = peer_request_allowed(true, "GET", false, 1);
    let duplicate = peer_request_allowed(true, "GET", false, 2);
    let unreadied = peer_request_allowed(false, "GET", false, 1);
    let head = peer_request_allowed(true, "HEAD", false, 1);
    proof {
        reveal_strlit("GET");
        reveal_strlit("HEAD");
    }
    assert((actual == (ready && method@ == "GET"@ && !query && headers == 1)) && allowed && !duplicate && !unreadied && !head); // checks peer_request_allowed_rule with diagnostics_cases::check_peer_request_allowed in binding_diagnostics::diagnostic_peer_request_requires_readiness_and_one_get_proof
}

pub fn check_peer_headers_allowed(status: u16, count: usize, advertised: Option<u64>, limit: u64) {
    let actual = peer_headers_allowed(status, count, advertised, limit);
    let exact = peer_headers_allowed(200, 1, Some(262_144), 262_144);
    let streamed = peer_headers_allowed(200, 1, None, 262_144);
    let wrong_status = peer_headers_allowed(201, 1, None, 262_144);
    let missing = peer_headers_allowed(200, 0, None, 262_144);
    let duplicate = peer_headers_allowed(200, 2, None, 262_144);
    let oversized = peer_headers_allowed(200, 1, Some(262_145), 262_144);
    let ghost acceptable = match advertised {
        Some(bytes) => bytes <= limit,
        None => true,
    };
    assert((actual == (status == 200 && count == 1 && acceptable)) && exact && streamed && !wrong_status && !missing && !duplicate && !oversized); // checks peer_headers_allowed_rule with diagnostics_cases::check_peer_headers_allowed in binding_diagnostics::diagnostic_peer_response_requires_exact_headers_and_bounded_bytes
}

pub fn check_overview_report_evidence(registered: usize, available: usize, page: bool, sample: bool) {
    let actual = overview_report_evidence(registered, available, page, sample);
    let missing = overview_report_evidence(3, 2, false, false);
    let capped = overview_report_evidence(1, 2, true, false);
    let clipped = overview_report_evidence(3, 3, false, true);
    let ghost exact = if available <= registered {
        actual.0 as int + available as int == registered as int
    } else {
        actual.0 == 0
    };
    assert(exact && (actual.1 == (page || sample)) && missing == (1usize, false) && capped == (0usize, true) && clipped == (0usize, true)); // checks overview_report_evidence_rule with diagnostics_cases::check_overview_report_evidence in binding_diagnostics::diagnostic_overview_counts_retained_sandboxes_and_reports_in_order
}

pub fn check_overview_size_allowed(bytes: usize, limit: usize) {
    let actual = overview_size_allowed(bytes, limit);
    let exact = overview_size_allowed(262_144, 262_144);
    let oversized = overview_size_allowed(262_145, 262_144);
    assert((actual == (bytes <= limit)) && exact && !oversized); // checks overview_size_allowed_rule with diagnostics_cases::check_overview_size_allowed in binding_diagnostics::diagnostic_overview_enforces_the_final_encoded_byte_limit
}

pub fn check_diagnostic_sample(observed: u64, now_ms: u64, holds: usize, maximum: usize) {
    let result = sample_allowed(observed, now_ms, holds, maximum);
    let exact = sample_allowed(7, 12_999, 64, 64);
    let stale = sample_allowed(7, 13_000, 64, 64);
    let future = sample_allowed(13, 12_999, 1, 64);
    let too_many = sample_allowed(7, 12_999, 65, 64);
    assert(result == (observed as int <= (now_ms as int) / 1000 <= observed as int + 5 && holds <= maximum) && exact && !stale && !future && !too_many); // checks diagnostic_sample_rule with diagnostics_cases::check_diagnostic_sample in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_hold(observed: u64, retry: Option<u64>) {
    let current = hold_allowed(true, 1, observed, observed, retry, true);
    let deferred = hold_allowed(true, 1, 14, 15, Some(316), true);
    let too_far = hold_allowed(true, 1, 14, 15, Some(317), true);
    let retrying = hold_allowed(true, 1, 15, 15, None, false);
    let wrong_phase = hold_allowed(true, 1, 15, 15, Some(15), false);
    let no_retry = hold_allowed(true, 1, 15, 15, None, true);
    let duplicate = hold_allowed(false, 1, 15, 15, None, false);
    let ghost deadline_valid = match retry {
        Some(time) => time as int <= observed as int + 301,
        None => false,
    };
    assert(current == deadline_valid && deferred && !too_far && retrying && !wrong_phase && !no_retry && !duplicate); // checks diagnostic_hold_rule with diagnostics_cases::check_diagnostic_hold in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_report_budget(bytes: usize) {
    let full = reserve_hold_bytes(Some(bytes), bytes);
    let empty = reserve_hold_bytes(None, 0);
    let exact = reserve_hold_bytes(Some(10), 9);
    let spare = reserve_hold_bytes(Some(10), 7);
    assert(full is None && empty is None && exact == Some(0usize) && spare == Some(2usize)); // checks diagnostic_report_budget_rule with diagnostics_cases::check_diagnostic_report_budget in binding_diagnostics::diagnostic_reports_retain_one_ordered_prefix
}

pub fn check_diagnostic_text(text: &str, maximum: usize) {
    let actual = valid_text(text, maximum);
    let exact = valid_text("id ", 3);
    let oversized = valid_text("id ", 2);
    let control = valid_text("id\u{0085}", 4);
    let empty = valid_text("", 4);
    proof {
        reveal_strlit("id ");
        reveal_strlit("id\u{0085}");
        reveal_strlit("");
        assert(is_ascii("id "));
        assert(is_ascii(""));
        is_ascii_spec_bytes("id ");
        is_ascii_spec_bytes("");
        assert("id ".spec_bytes().len() == 3);
        assert("".spec_bytes().len() == 0);
        assert("id\u{0085}"@[2] == '\u{0085}');
        assert(exists |i: int| 0 <= i < "id\u{0085}"@.len() && 127 <= ((#[trigger] "id\u{0085}"@[i]) as u32) < 160);
    }
    let ghost clean = forall |index: int| 0 <= index < text@.len() ==> {
        let value = (#[trigger] text@[index]) as u32;
        value >= 32 && (value < 127 || value >= 160)
    };
    assert(actual == (1 <= text.spec_bytes().len() <= maximum && clean) && exact && !oversized && !control && !empty); // checks diagnostic_text_rule with diagnostics_cases::check_diagnostic_text in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_report_capacity(reporters: usize) {
    let possible = report_capacity(reporters, 262144);
    let exact = report_capacity(3, 1792);
    let insufficient = report_capacity(3, 1791);
    let overflow = report_capacity(usize::MAX, 262144);
    let ghost accounted = match possible {
        Some(remaining) => remaining as int + 256 * reporters as int == 261120,
        None => 256 * reporters as int > 261120,
    };
    assert(accounted && exact == Some(0usize) && insufficient is None && overflow is None); // checks diagnostic_report_capacity_rule with diagnostics_cases::check_diagnostic_report_capacity in binding_diagnostics::diagnostic_reports_retain_one_ordered_prefix
}

pub fn check_diagnostic_sandbox_absent(holds: &[HoldObservation<'_>], end: usize, id: &str) {
    let actual = diagnostic_sandbox_absent(holds, end, id);
    let absent = diagnostic_sandbox_absent(holds, 0, "sandbox");
    let invalid = diagnostic_sandbox_absent(&[], 1, "sandbox");
    let ghost exact = end <= holds.len()
        && forall |i: int| 0 <= i < end ==> (#[trigger] holds@[i]).sandbox@ != id@;
    assert(actual == exact && absent && !invalid); // checks diagnostic_sandbox_absent_rule with diagnostics_cases::check_diagnostic_sandbox_absent in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
}

pub fn check_diagnostic_holds(holds: &[HoldObservation<'_>], observed: u64) {
    let actual = diagnostic_holds_allowed(holds, observed);
    let empty = diagnostic_holds_allowed(&[], 7);
    let first = HoldObservation {
        sandbox: "sandbox", owner: "owner", attempts: 1, first: 6, retry: None, deferred: false,
    };
    let second = HoldObservation {
        sandbox: "sandbox", owner: "other", attempts: 2, first: 7, retry: Some(8), deferred: true,
    };
    let duplicates: &[HoldObservation] = &[first, second];
    let bad_owner = HoldObservation {
        sandbox: "sandbox", owner: "", attempts: 1, first: 6, retry: None, deferred: false,
    };
    let invalid_owners: &[HoldObservation] = &[bad_owner];
    let duplicate = diagnostic_holds_allowed(duplicates, 7);
    let invalid = diagnostic_holds_allowed(invalid_owners, 7);
    proof {
        reveal_strlit("");
        assert(is_ascii(""));
        is_ascii_spec_bytes("");
        assert(duplicates@ =~= seq![first, second]);
        assert(invalid_owners@ =~= seq![bad_owner]);
        assert(!valid_hold_at(duplicates@, 1, 7));
        assert(!valid_hold_at(invalid_owners@, 0, 7));
        assert forall |i: int| 0 <= i < holds.len() && actual implies
            (#[trigger] holds@[i]).attempts > 0 && holds@[i].first <= observed by {
            assert(valid_hold_at(holds@, i, observed));
        }
    }
    assert(empty && !duplicate && !invalid // checks diagnostic_holds_rule with diagnostics_cases::check_diagnostic_holds in binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
        && (actual ==> forall |i: int| 0 <= i < holds.len() ==>
            (#[trigger] holds@[i]).attempts > 0 && holds@[i].first <= observed));
}

}
