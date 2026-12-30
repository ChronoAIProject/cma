use vstd::string::StringSliceAdditionalSpecFns;

verus! {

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

}
