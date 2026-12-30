verus! {
    pub open spec fn valid_window_rule(opened: u128, expires: u128) -> bool {
        expires > opened
    }

    pub open spec fn valid_stamp_rule(utc: u128, uncertainty: u128) -> bool {
        utc as int - uncertainty > 0
    }

    pub open spec fn timestamp_range(utc: u128, uncertainty: u128) -> bool {
        utc < 1_000_000_000_000_000_000_000_000_000_000
            && uncertainty < 1_000_000_000_000_000_000_000_000_000_000
    }

    pub open spec fn bounds_rule(utc: u128, uncertainty: u128) -> (u128, u128) {
        (if utc >= uncertainty { (utc - uncertainty) as u128 } else { 0 }, (utc + uncertainty) as u128)
    }

    pub open spec fn observation_rule(
        opened: u128, expires: u128, now: u128, stamp: ClockReading<'_>, renewal_ms: Option<i64>,
    ) -> Timing {
        let deadline = if renewal_ms.is_some() { renewal_ms.unwrap() as int * 1_000_000 } else { 0 };
        let outside = stamp.latest < opened || now < stamp.earliest;
        let inside = opened <= stamp.earliest && stamp.latest <= now;
        if now >= expires {
            Timing::Expired
        } else if outside {
            Timing::Invalid
        } else if !inside {
            Timing::Ambiguous
        } else if renewal_ms.is_some() && deadline <= stamp.earliest {
            Timing::Invalid
        } else if renewal_ms.is_some() && deadline <= stamp.latest {
            Timing::Ambiguous
        } else {
            Timing::Valid
        }
    }

    pub open spec fn order_rule(first: ClockReading<'_>, second: ClockReading<'_>) -> Order {
        let use_mono = first.clock@ == second.clock@ && first.monotonic.is_some() && second.monotonic.is_some();
        if use_mono {
            if first.monotonic.unwrap() > second.monotonic.unwrap() { Order::After } else { Order::BeforeOrEqual }
        } else if first.latest <= second.earliest {
            Order::BeforeOrEqual
        } else if second.latest < first.earliest {
            Order::After
        } else {
            Order::Unknown
        }
    }

    pub open spec fn fault_rule(
        opened: u128, now: u128, begin: ClockReading<'_>, observed: ClockReading<'_>, end: ClockReading<'_>,
    ) -> FaultTiming {
        let before = order_rule(begin, observed);
        let after = order_rule(observed, end);
        let impossible = before == Order::After || after == Order::After
            || opened > begin.latest || now < end.earliest;
        let ordered = before == Order::BeforeOrEqual && after == Order::BeforeOrEqual
            && opened <= begin.earliest && end.latest <= now;
        if impossible { FaultTiming::Invalid } else if ordered { FaultTiming::Valid } else { FaultTiming::Ambiguous }
    }
}
