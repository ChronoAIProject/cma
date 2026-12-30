use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn peer_relay_url_allowed_rule(parts: PeerUrlParts, result: bool) -> bool {
    let transport = set!["http"@, "https"@].contains(parts.scheme@);
    let origin = parts.host && parts.path@ == "/"@;
    let address_only = (parts.username@, parts.password, parts.query, parts.fragment)
        == (""@, false, false, false);
    result == (transport && origin && address_only)
}

pub open spec fn peer_request_allowed_rule(ready: bool, method: &str, query: bool, proof_headers: usize, result: bool) -> bool {
    !result == (!ready || method@ != "GET"@ || query || proof_headers != 1)
}

pub open spec fn peer_headers_allowed_rule(
    status: u16, proof_headers: usize, advertised: Option<u64>, maximum: u64, result: bool,
) -> bool {
    let oversized = match advertised {
        Some(length) => length > maximum,
        None => false,
    };
    !result == (status != 200 || proof_headers != 1 || oversized)
}

pub open spec fn overview_report_evidence_rule(
    registered: usize, available: usize, page_truncated: bool, sample_truncated: bool, result: (usize, bool),
) -> bool {
    let missing = registered as int - available as int;
    result.0 as int == (if missing > 0 { missing } else { 0 })
        && (!result.1 == (!page_truncated && !sample_truncated))
}

pub open spec fn overview_size_allowed_rule(bytes: usize, maximum: usize, result: bool) -> bool {
    !result == (bytes > maximum)
}

pub open spec fn diagnostic_timestamps_rule(first: &[u8], retry: Option<&[u8]>, result: bool) -> bool {
    let sizes = (first@.len(), match retry { Some(value) => value@.len(), None => 0 });
    result == (sizes.0 <= 64 && sizes.1 <= 64)
}

pub open spec fn diagnostic_sample_rule(observed: u64, now_ms: u64, holds: usize, maximum: usize, result: bool) -> bool {
    let now = (now_ms as int) / 1000;
    result == (observed as int <= now <= observed as int + 5 && holds <= maximum)
}

pub open spec fn diagnostic_hold_rule(distinct: bool, attempts: u32, first: u64, observed: u64, retry: Option<u64>, deferred: bool, result: bool) -> bool {
    let phase_consistent = (retry is Some) == deferred;
    let retry_in_range = match retry {
        Some(time) => time as int <= observed as int + 301,
        None => true,
    };
    result == (distinct && attempts > 0 && first <= observed && phase_consistent && retry_in_range)
}

pub open spec fn diagnostic_report_budget_rule(remaining: Option<usize>, bytes: usize, result: Option<usize>) -> bool {
    match (remaining, result) {
        (Some(limit), Some(left)) => left as int + bytes as int + 1 == limit as int,
        (Some(limit), None) => limit <= bytes,
        (None, None) => true,
        (None, Some(_)) => false,
    }
}

pub open spec fn diagnostic_text_rule(text: &str, maximum: usize, result: bool) -> bool {
    result == (1 <= text.spec_bytes().len() <= maximum && !super::target_text::has_control(text@))
}

pub open spec fn diagnostic_report_capacity_rule(reporters: usize, maximum: usize, result: Option<usize>) -> bool {
    let overhead = 1024 + 256 * reporters as int;
    match result {
        Some(remaining) => remaining as int + overhead == maximum as int,
        None => maximum < overhead,
    }
}

pub open spec fn diagnostic_sandbox_absent_rule(
    holds: Seq<HoldObservation<'_>>, end: usize, sandbox: &str, result: bool,
) -> bool {
    result == (end <= holds.len()
        && forall |j: int| 0 <= j < end ==> (#[trigger] holds[j]).sandbox@ != sandbox@)
}

pub open spec fn valid_hold_at(holds: Seq<HoldObservation<'_>>, index: int, observed: u64) -> bool {
    let hold = holds[index];
    &&& 1 <= hold.sandbox.spec_bytes().len() <= 256
    &&& 1 <= hold.owner.spec_bytes().len() <= 512
    &&& !super::target_text::has_control(hold.sandbox@)
    &&& !super::target_text::has_control(hold.owner@)
    &&& forall |prior: int| 0 <= prior < index ==> (#[trigger] holds[prior]).sandbox@ != hold.sandbox@
    &&& hold.attempts > 0
    &&& hold.first <= observed
    &&& hold.deferred == (hold.retry is Some)
    &&& (hold.retry matches Some(time) ==> time as int <= observed as int + 301)
}

pub open spec fn diagnostic_holds_rule(
    holds: Seq<HoldObservation<'_>>, observed: u64, result: bool,
) -> bool {
    result == (forall |i: int| 0 <= i < holds.len() ==> #[trigger] valid_hold_at(holds, i, observed))
}

}
