verus! {

pub(crate) open spec fn safe_positive_rule(value: u64, accepted: bool) -> bool {
    accepted == (0 < value <= 9_007_199_254_740_991)
}

pub(crate) open spec fn receipt_size_rule(bytes: usize, accepted: bool) -> bool {
    accepted == (bytes <= 8192)
}

pub(crate) open spec fn clock_bounds_rule(utc: u128, uncertainty: u128, bounds: (u128, u128)) -> bool {
    bounds.0 as int == (if utc < uncertainty { 0int } else { utc as int - uncertainty as int })
        && bounds.1 as int == utc as int + uncertainty as int
}

pub(crate) open spec fn window_rule(
    earliest: u128, latest: u128, opened: u128, now: u128, decision: WindowDecision,
) -> bool {
    let intersects = latest >= opened && earliest <= now;
    let contained = earliest >= opened && latest <= now;
    match decision {
        WindowDecision::Outside => !intersects,
        WindowDecision::Ambiguous => intersects && !contained,
        WindowDecision::Contained => intersects && contained,
    }
}


pub(crate) open spec fn receipt_acceptance_rule(checks: ReceiptChecks, decision: ReceiptDecision) -> bool {
    let conditions = seq![
        checks.valid, checks.candidate, checks.scope, checks.source_and_clock,
        checks.kind, checks.authority, checks.artifact,
    ];
    let index = match decision {
        ReceiptDecision::Malformed => 0int,
        ReceiptDecision::Candidate => 1,
        ReceiptDecision::Scope => 2,
        ReceiptDecision::Source => 3,
        ReceiptDecision::Kind => 4,
        ReceiptDecision::Authority => 5,
        ReceiptDecision::Artifact => 6,
        ReceiptDecision::Accepted => 7,
    };
    (forall |passed: int| 0 <= passed < index ==> #[trigger] conditions[passed])
        && (index == conditions.len() || !conditions[index])
}

pub(crate) open spec fn clock_order_rule(
    first: (u128, u128),
    second: (u128, u128),
    monotonic: Option<(u128, u128)>,
    order: ClockOrder,
) -> bool {
    if let Some((left, right)) = monotonic {
        match order {
            ClockOrder::Before => left < right,
            ClockOrder::Equal => left == right,
            ClockOrder::After => left > right,
            ClockOrder::Ambiguous => false,
        }
    } else {
        match order {
            ClockOrder::Before => first.1 < second.0,
            ClockOrder::Equal => first.1 == second.0,
            ClockOrder::After => first.1 > second.0 && first.0 > second.1,
            ClockOrder::Ambiguous => first.1 > second.0 && first.0 <= second.1,
        }
    }
}

pub(crate) open spec fn renewal_time_rule(
    earliest: u128, latest: u128, lease_end: u128, decision: WindowDecision,
) -> bool {
    match decision {
        WindowDecision::Outside => earliest >= lease_end,
        WindowDecision::Ambiguous => earliest < lease_end <= latest,
        WindowDecision::Contained => earliest < lease_end && latest < lease_end,
    }
}

pub(crate) open spec fn fault_time_rule(
    begin: (u128, u128), end: (u128, u128), left: ClockOrder, right: ClockOrder,
    opened: u128, now: u128, decision: WindowDecision,
) -> bool {
    let fits = opened <= begin.1 && end.0 <= now;
    let fully_in_window = opened <= begin.0 && end.1 <= now;
    let possible_order = !(left is After) && !(right is After);
    let established_order = (left is Before || left is Equal) && (right is Before || right is Equal);
    match decision {
        WindowDecision::Outside => !(fits && possible_order),
        WindowDecision::Ambiguous => fits && possible_order && !(fully_in_window && established_order),
        WindowDecision::Contained => fits && possible_order && fully_in_window && established_order,
    }
}

pub(crate) open spec fn alphanumeric(byte: u8) -> bool {
    (48 <= byte <= 57) || (65 <= byte <= 90) || (97 <= byte <= 122)
}

pub(crate) open spec fn ascii_alphanumeric_rule(byte: u8, allowed: bool) -> bool {
    allowed == alphanumeric(byte)
}

pub(crate) open spec fn id_suffix_byte(byte: u8) -> bool {
    alphanumeric(byte) || byte == 45 || byte == 46 || byte == 58 || byte == 95
}

pub(crate) open spec fn opaque_id_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed == (1 <= bytes.len() <= 128 && alphanumeric(bytes[0])
        && forall |i: int| 0 <= i < bytes.len() ==> id_suffix_byte(#[trigger] bytes[i]))
}

pub(crate) open spec fn timestamp_limit_rule(value: u128, allowed: bool) -> bool {
    allowed == (value as int <= 999_999_999_999_999_999_999_999_999_999)
}

} // verus!
