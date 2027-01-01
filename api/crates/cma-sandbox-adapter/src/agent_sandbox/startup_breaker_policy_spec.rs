verus! {

pub open spec fn startup_restart_limit_rule(restarts: u32, result: bool) -> bool {
    result <==> restarts >= 3
}

pub open spec fn startup_recovery_history_rule(restarts: u32, elapsed_nanos: u128, result: bool) -> bool {
    result <==> restarts >= 3 && 0 < elapsed_nanos < 120_000_000_000
}

pub open spec fn startup_record_eviction_rule(count: usize, recorded: bool, result: bool) -> bool {
    result <==> !recorded && count >= 1024
}

pub open spec fn startup_boot_replaced_rule(recorded: Option<&str>, current: &str, result: bool) -> bool {
    result <==> recorded.is_some() && recorded.unwrap()@ != current@
}

pub open spec fn startup_evidence_needed_rule(
    boot: &str, current_boot: &str, inspected: bool,
    delivered: (&str, u32), current: (&str, u32), result: bool,
) -> bool {
    result <==> boot@ == current_boot@ && !inspected
        && (delivered.0@ != current.0@ || delivered.1 < current.1)
}

pub open spec fn startup_waiting_evidence_rule(
    boot: &str, current_boot: &str, inspected: bool,
    delivered_process: &str, observed_process: &str, result: bool,
) -> bool {
    result <==> boot@ == current_boot@ && delivered_process@ == observed_process@ && !inspected
}

pub open spec fn startup_delivery_pending_rule(inspected: Option<bool>, result: bool) -> bool {
    result <==> inspected.is_some() && !inspected.unwrap()
}

pub open spec fn startup_fast_failure_rule(
    delivered: &str, observed: &str, failed: bool, elapsed_nanos: i128, result: bool,
) -> bool {
    result <==> failed && delivered@ == observed@ && elapsed_nanos <= 120_000_000_000
}

pub open spec fn startup_count_failure_rule(
    previous: u32, relearned: bool, open: bool, result: (u32, bool),
) -> bool {
    let count = if previous == u32::MAX { u32::MAX as int } else { previous as int + 1 };
    result.0 == count && (result.1 <==> !open && (relearned || 3 <= count))
}

pub open spec fn startup_probe_pending_rule(remaining_nanos: Option<u128>, result: bool) -> bool {
    result <==> remaining_nanos.is_some() && remaining_nanos.unwrap() > 0
}

pub open spec fn startup_probe_backoff_rule(interval_seconds: u64, result: u64) -> bool {
    let doubled = 2 * interval_seconds as int;
    result == if doubled <= 3_600 { doubled } else { 3_600 }
}

pub open spec fn startup_record_matches_rule(
    recorded: (&str, &str, u64), observed: (&str, &str, u64), result: bool,
) -> bool {
    result <==> recorded.0@ == observed.0@ && recorded.1@ == observed.1@ && recorded.2 == observed.2
}

pub open spec fn startup_same_incarnation(
    recorded: (&str, &str, u32), observed: (&str, &str, u32),
) -> bool {
    recorded.0@ == observed.0@ && recorded.1@ == observed.1@ && recorded.2 == observed.2
}

pub open spec fn startup_incarnation_matches_rule(
    recorded: (&str, &str, u32), observed: (&str, &str, u32), result: bool,
) -> bool {
    result <==> startup_same_incarnation(recorded, observed)
}

pub open spec fn startup_replace_delivery_rule(
    recorded: Option<(&str, &str, u32)>, observed: (&str, &str, u32), result: bool,
) -> bool {
    result <==> match recorded {
        None => true,
        Some(previous) => previous.2 <= observed.2 && !startup_same_incarnation(previous, observed),
    }
}

}
