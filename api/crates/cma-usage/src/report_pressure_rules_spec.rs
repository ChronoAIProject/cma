verus! {

pub open spec fn report_checkout_pressure_rule(
    previous: u8, gap_ns: Option<u128>, duration_ns: u128, deadline_ns: u128,
    failed: bool, plan: &ReportCheckoutPressure,
) -> bool {
    let slow = duration_ns > 250_000_000;
    let consecutive = gap_ns matches Some(gap) && gap <= 1_000_000_000;
    let hard = duration_ns > deadline_ns;
    &&& plan.keep_sample <==> slow
    &&& !slow ==> plan.streak == 0
    &&& slow && !consecutive ==> plan.streak == 1
    &&& slow && consecutive ==> (
        plan.streak as int == if previous < u8::MAX { previous as int + 1 } else { u8::MAX as int }
    )
    &&& (plan.cause matches Some(ReportPressureCause::CheckoutFailed)) <==> failed
    &&& (plan.cause matches Some(ReportPressureCause::CheckoutDeadline)) <==> (!failed && hard)
    &&& (plan.cause matches Some(ReportPressureCause::SustainedSlowCheckout))
        <==> (!failed && !hard && plan.streak >= 3)
}

pub open spec fn report_track_checkout_rule(
    failed: bool, tracked_count: Option<usize>, track: ReportTrackCheckout,
) -> bool {
    &&& (track is Skip) <==> failed || (tracked_count matches Some(count) && count >= 32)
    &&& (track is ReadCount) <==> !failed && tracked_count.is_none()
    &&& (track is Insert) <==> !failed && (tracked_count matches Some(count) && count < 32)
}

pub open spec fn report_hold_pressure_rule(elapsed_ns: Option<u128>, deadline_ns: u128, opens: bool) -> bool {
    opens <==> (elapsed_ns matches Some(elapsed) && elapsed > deadline_ns)
}

pub open spec fn report_pressure_refuses_rule(until: u64, at: u64, refuse: bool) -> bool {
    refuse <==> at < until
}

pub open spec fn report_circuit_deadline_rule(at: u64, deadline: Option<u64>) -> bool {
    &&& deadline.is_none() <==> at as int + 30 > u64::MAX as int
    &&& deadline matches Some(until) ==> until as int == at as int + 30
}

pub open spec fn report_circuit_publication_rule(previous: u64, deadline: u64, until: u64) -> bool {
    &&& until >= previous && until >= deadline
    &&& until == previous || until == deadline
}

}
