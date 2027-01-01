verus! {

pub open spec fn network_policy_byte_count_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 65_536
}

pub open spec fn network_policy_list_counts_rule(first: usize, second: usize, result: bool) -> bool {
    result <==> first <= 64 && second <= 64
}

pub open spec fn network_policy_port_range_rule(begin: Option<i32>, end: Option<i32>, result: bool) -> bool {
    result <==> (match begin { None => end is None, Some(port) =>
        1 <= port <= 65_535 && (match end { None => true, Some(last) => port <= last <= 65_535 }) })
}

pub open spec fn network_policy_byte_step_rule(current: usize, additional: usize, result: (usize, bool)) -> bool {
    let sum = current as int + additional as int;
    let length = if sum > usize::MAX as int { usize::MAX as int } else { sum };
    result.0 as int == length && result.1 == (length <= 65_536)
}

pub open spec fn network_policy_block_selectors_rule(namespace: bool, pod: bool, result: bool) -> bool {
    result <==> !namespace && !pod
}

pub open spec fn network_policy_cidr_canonical_rule(raw: &str, rendered: &str, address: u128, truncated: u128, result: bool) -> bool {
    result <==> raw@ == rendered@ && address == truncated
}

pub open spec fn network_policy_exclusion_rule(parent: &str, child: &str, contains: bool, result: bool) -> bool {
    result <==> contains && parent@ != child@
}

pub open spec fn network_policy_port_allowed_rule(protocol: Option<&str>, port: PolicyPort, end: Option<i32>, result: bool) -> bool {
    result <==> (match protocol { None => true, Some(value) => value@ == "TCP"@ || value@ == "UDP"@ || value@ == "SCTP"@ })
        && (match port { PolicyPort::Named => false, PolicyPort::Absent => end is None, PolicyPort::Number(begin) =>
            1 <= begin <= 65_535 && (match end { None => true, Some(last) => begin <= last <= 65_535 }) })
}

#[verifier::prophetic]
pub open spec fn network_policy_entry_matches<'a, T, F: Fn(&'a T) -> bool>(row: &'a T, check: F) -> bool {
    check.ensures((row,), true)
}

#[verifier::prophetic]
pub open spec fn network_policy_entry_answer<'a, T, F: Fn(&'a T) -> bool>(row: &'a T, check: F) -> bool {
    &&& check.requires((row,))
    &&& (check.ensures((row,), true) || check.ensures((row,), false))
    &&& forall |one: bool, other: bool| #[trigger] check.ensures((row,), one) && #[trigger] check.ensures((row,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn network_policy_entry_answers<'a, T, F: Fn(&'a T) -> bool>(rows: &'a [T], check: F) -> bool {
    forall |i: int| 0 <= i < rows@.len()
        && (forall |past: int| 0 <= past < i ==> #[trigger] network_policy_entry_matches(&rows@[past], check))
        ==> #[trigger] network_policy_entry_answer(&rows@[i], check)
}

#[verifier::prophetic]
pub open spec fn network_policy_all_rule<'a, T, F: Fn(&'a T) -> bool>(rows: &'a [T], check: F, result: bool) -> bool {
    result <==> (forall |i: int| 0 <= i < rows@.len() ==> #[trigger] network_policy_entry_matches(&rows@[i], check))
}

}
