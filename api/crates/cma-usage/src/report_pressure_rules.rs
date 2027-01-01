//! Decisions for the reporting pool's individual checkout and hold samples.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_pressure_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportPressureCause {
    CheckoutFailed,
    CheckoutDeadline,
    SustainedSlowCheckout,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReportTrackCheckout {
    Skip,
    ReadCount,
    Insert,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportCheckoutPressure {
    pub streak: u8,
    pub keep_sample: bool,
    pub cause: Option<ReportPressureCause>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    report_checkout_pressure_rule(previous, gap_ns, duration_ns, deadline_ns, failed, &plan)
))]
pub fn report_checkout_pressure(
    previous: u8,
    gap_ns: Option<u128>,
    duration_ns: u128,
    deadline_ns: u128,
    failed: bool,
) -> ReportCheckoutPressure {
    let keep_sample = duration_ns > 250_000_000;
    let streak = if keep_sample {
        match gap_ns {
            Some(gap) if gap <= 1_000_000_000 => previous.saturating_add(1),
            _ => 1,
        }
    } else {
        0
    };
    let cause = if failed {
        Some(ReportPressureCause::CheckoutFailed)
    } else if duration_ns > deadline_ns {
        Some(ReportPressureCause::CheckoutDeadline)
    } else if streak >= 3 {
        Some(ReportPressureCause::SustainedSlowCheckout)
    } else {
        None
    };
    ReportCheckoutPressure { streak, keep_sample, cause }
}

#[cfg_attr(verus_keep_ghost, verus_spec(track => ensures report_track_checkout_rule(failed, tracked_count, track)))]
pub fn report_track_checkout(failed: bool, tracked_count: Option<usize>) -> ReportTrackCheckout {
    if failed {
        return ReportTrackCheckout::Skip;
    }
    match tracked_count {
        None => ReportTrackCheckout::ReadCount,
        Some(count) if count < 32 => ReportTrackCheckout::Insert,
        Some(_) => ReportTrackCheckout::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(opens => ensures report_hold_pressure_rule(elapsed_ns, deadline_ns, opens)))]
pub fn report_hold_pressure(elapsed_ns: Option<u128>, deadline_ns: u128) -> bool {
    matches!(elapsed_ns, Some(elapsed) if elapsed > deadline_ns)
}

#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures report_pressure_refuses_rule(until, at, refuse)))]
pub fn report_pressure_refuses(until: u64, at: u64) -> bool {
    until > at
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures report_circuit_deadline_rule(at, deadline)))]
pub fn report_circuit_deadline(at: u64) -> Option<u64> {
    at.checked_add(30)
}

#[cfg_attr(verus_keep_ghost, verus_spec(until => ensures report_circuit_publication_rule(previous, deadline, until)))]
pub fn report_circuit_publication(previous: u64, deadline: u64) -> u64 {
    if previous > deadline { previous } else { deadline }
}
