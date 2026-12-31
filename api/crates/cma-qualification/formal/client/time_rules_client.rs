use cma_qualification::proof_rules::time_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_window(opened: u128, expires: u128) {
        let result = valid_window(opened, expires);
        assert(result <==> opened < expires); // checks valid_window_rule with time_rules::check_window in evidence::witness_time_bounds
        let valid = valid_window(10, 11);
        let empty = valid_window(10, 10);
        assert(valid && !empty);
    }

    pub fn check_stamp(utc: u128, uncertainty: u128) {
        let result = valid_stamp(utc, uncertainty);
        assert(result <==> utc > uncertainty); // checks valid_stamp_rule with time_rules::check_stamp in evidence::witness_time_bounds
        let positive = valid_stamp(2, 1);
        let touches_epoch = valid_stamp(1, 1);
        assert(positive && !touches_epoch);
    }

    pub fn check_bounds(utc: u128, uncertainty: u128)
        requires utc < 1_000_000_000_000_000_000_000_000_000_000,
            uncertainty < 1_000_000_000_000_000_000_000_000_000_000,
    {
        let result = bounds(utc, uncertainty);
        assert(result.0 as int == if utc >= uncertainty { utc - uncertainty } else { 0 }); // checks bounds_rule with time_rules::check_bounds in evidence::witness_time_bounds
        assert(result.1 as int == utc + uncertainty);
        let exact = bounds(10, 3);
        let saturated = bounds(2, 3);
        assert(exact == (7, 13) && saturated == (0, 5));
    }

    pub fn check_observation(opened: u128, expires: u128, now: u128, stamp: ClockReading<'_>, renewal_ms: Option<i64>) {
        let result = within_window(opened, expires, now, stamp, renewal_ms);
        assert(result == Timing::Expired <==> now >= expires); // checks observation_rule with time_rules::check_observation in evidence::witness_time_bounds
        assert(result == Timing::Valid ==> stamp.latest <= now && stamp.earliest >= opened
            && (renewal_ms.is_none() || (renewal_ms.unwrap() as int * 1_000_000 > stamp.latest
                && renewal_ms.unwrap() as int * 1_000_000 > stamp.earliest)));
        let exact = ClockReading { clock: "clock", earliest: 10, latest: 15, monotonic: None };
        let inside = within_window(10, 16, 15, exact, None);
        let outside = within_window(16, 20, 17, exact, None);
        let expired = within_window(10, 15, 15, exact, None);
        let ambiguous = within_window(11, 16, 15, exact, None);
        assert(inside == Timing::Valid && outside == Timing::Invalid);
        assert(expired == Timing::Expired && ambiguous == Timing::Ambiguous);
    }

    pub fn check_order(first: ClockReading<'_>, second: ClockReading<'_>) {
        let result = order(first, second);
        assert(first.clock@ == second.clock@ && first.monotonic.is_some() && second.monotonic.is_some() ==> (result == Order::After <==> first.monotonic.unwrap() > second.monotonic.unwrap())); // checks order_rule with time_rules::check_order in evidence::fault_time_uses_same_clock_monotonic
        let one = ClockReading { clock: "clock", earliest: 500, latest: 600, monotonic: Some(1) };
        let two = ClockReading { clock: "clock", earliest: 30, latest: 40, monotonic: Some(2) };
        let first = order(one, two);
        let second = order(two, one);
        assert(first == Order::BeforeOrEqual && second == Order::After);
    }

    pub fn check_fault(opened: u128, now: u128, begin: ClockReading<'_>, observed: ClockReading<'_>, end: ClockReading<'_>) {
        let result = fault_window(opened, now, begin, observed, end);
        assert(result == FaultTiming::Valid ==> begin.earliest >= opened && end.latest <= now); // checks fault_rule with time_rules::check_fault in evidence::fault_time_uses_same_clock_monotonic
        let a = ClockReading { clock: "clock", earliest: 10, latest: 20, monotonic: None };
        let b = ClockReading { clock: "clock", earliest: 20, latest: 30, monotonic: None };
        let c = ClockReading { clock: "clock", earliest: 30, latest: 40, monotonic: None };
        let complete = fault_window(10, 40, a, b, c);
        let left_overlaps = fault_window(11, 40, a, b, c);
        let outside = fault_window(21, 40, a, b, c);
        assert(complete == FaultTiming::Valid);
        assert(left_overlaps == FaultTiming::Ambiguous && outside == FaultTiming::Invalid);
    }
}
