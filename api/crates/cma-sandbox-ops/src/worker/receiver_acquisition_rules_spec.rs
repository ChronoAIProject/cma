verus! {
pub open spec fn receiver_candidate_parent_rule(candidate: &str, parent: &str, accepted: bool) -> bool {
    accepted <==> candidate@ == parent@
}

pub open spec fn receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind, accepted: bool) -> bool {
    accepted <==> (!(kind is RetireSandbox) && (expected is None || expected.unwrap()@ == durable@))
}
}
