use cma_runtime_wire::agent_sandbox::network_policy_rules::*;
use vstd::prelude::*;

verus! {

pub fn network_policy_bytes(bytes: usize) {
    let result = network_policy_byte_count(bytes);
    let limit = network_policy_byte_count(65_536);
    let excess = network_policy_byte_count(65_537);
    assert(result == (bytes <= 65_536) && limit && !excess); // checks network_policy_byte_count_rule with network_policy_client::network_policy_bytes in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_counts(first: usize, second: usize) {
    let result = network_policy_list_counts(first, second);
    let exact = network_policy_list_counts(64, 64);
    let left = network_policy_list_counts(65, 64);
    let right = network_policy_list_counts(64, 65);
    assert(result == (first <= 64 && second <= 64) && exact && !left && !right); // checks network_policy_list_counts_rule with network_policy_client::network_policy_counts in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_range(begin: Option<i32>, end: Option<i32>) {
    let result = network_policy_port_range(begin, end);
    let exact = network_policy_port_range(Some(65_535), Some(65_535));
    let backwards = network_policy_port_range(Some(9090), Some(8080));
    let no_start = network_policy_port_range(None, Some(9090));
    let empty = network_policy_port_range(None, None);
    assert(result == (match (begin, end) { (None, None) => true, (None, Some(_)) => false, (Some(a), None) => 1 <= a <= 65_535, (Some(a), Some(b)) => 1 <= a <= b <= 65_535 }) && exact && !backwards && !no_start && empty); // checks network_policy_port_range_rule with network_policy_client::network_policy_range in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_byte_append(current: usize, additional: usize) {
    let result = network_policy_byte_step(current, additional);
    let overflow = network_policy_byte_step(usize::MAX, 1);
    let exact = network_policy_byte_step(65_535, 1);
    let excess = network_policy_byte_step(65_535, 2);
    let ghost sum = current as int + additional as int;
    assert(result.0 as int == if sum > usize::MAX as int { usize::MAX as int } else { sum } && result.1 == (sum <= 65_536) && overflow == (usize::MAX, false) && exact == (65_536, true) && excess == (65_537, false)); // checks network_policy_byte_step_rule with network_policy_client::network_policy_byte_append in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_selectors(namespace: bool, pod: bool) {
    let result = network_policy_block_selectors(namespace,pod);
    let allowed = network_policy_block_selectors(false,false);
    let foreign_namespace = network_policy_block_selectors(true,false);
    let foreign_pod = network_policy_block_selectors(false,true);
    assert(result == (!namespace && !pod) && allowed && !foreign_namespace && !foreign_pod); // checks network_policy_block_selectors_rule with network_policy_client::network_policy_selectors in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_cidr(raw: &str, rendered: &str, address: u128, truncated: u128) {
    let result = network_policy_cidr_canonical(raw,rendered,address,truncated);
    let exact = network_policy_cidr_canonical("10.0.0.0/24","10.0.0.0/24",10,10);
    let text = network_policy_cidr_canonical("10.0.0.1/24","10.0.0.0/24",10,10);
    let host = network_policy_cidr_canonical("10.0.0.1/24","10.0.0.1/24",11,10);
    assert(result == (raw@ == rendered@ && address == truncated) && exact && !text && !host); // checks network_policy_cidr_canonical_rule with network_policy_client::network_policy_cidr in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_excluded(parent: &str, child: &str, contains: bool) {
    let result = network_policy_exclusion(parent,child,contains);
    let narrower = network_policy_exclusion("p","c",true);
    let outside = network_policy_exclusion("p","c",false);
    let same = network_policy_exclusion("p","p",true);
    assert(result == (contains && parent@ != child@) && narrower && !outside && !same); // checks network_policy_exclusion_rule with network_policy_client::network_policy_excluded in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_port(protocol: Option<&str>, port: PolicyPort, end: Option<i32>) {
    use PolicyPort::*;
    let result = network_policy_port_allowed(protocol,port,end);
    let sctp = network_policy_port_allowed(Some("SCTP"),Number(80),Some(80));
    let udp = network_policy_port_allowed(Some("UDP"),Absent,None);
    let invalid = network_policy_port_allowed(Some("tcp"),Number(80),None);
    let named = network_policy_port_allowed(None,Named,None);
    assert(result == ((match protocol { None => true, Some(value) => value@ == "TCP"@ || value@ == "UDP"@ || value@ == "SCTP"@ }) && match port { Named => false, Absent => end is None, Number(b) => 1 <= b <= 65_535 && match end { None => true, Some(e) => b <= e <= 65_535 } }) && sctp && udp && !invalid && !named); // checks network_policy_port_allowed_rule with network_policy_client::network_policy_port in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_every_entry() {
    let rows: &[bool] = &[true, false, true];
    let check = |entry: &bool| -> (result: bool) ensures result == *entry { *entry };
    let result = network_policy_all(rows, check);
    let all: &[bool] = &[true,true];
    let accepted = network_policy_all(all, check);
    proof {
        assert(rows@ =~= seq![true,false,true]);
        assert(all@ =~= seq![true,true]);
        assert(!network_policy_entry_matches(&rows@[1], check));
        assert forall |i: int| 0 <= i < all@.len() implies #[trigger] network_policy_entry_matches(&all@[i], check) by {
            assert(all@[i]);
        }
    }
    assert(!result && accepted); // checks network_policy_all_rule with network_policy_client::network_policy_every_entry in network_policy::network_value_decisions_preserve_exact_bounds
}

proof fn network_policy_all_has_one_answer<'a,T,F: Fn(&'a T)->bool>(rows: &'a [T],check:F,one:bool,other:bool)
    requires network_policy_entry_answers(rows,check), network_policy_all_rule(rows,check,one), network_policy_all_rule(rows,check,other),
    ensures one == other,
{}

}
