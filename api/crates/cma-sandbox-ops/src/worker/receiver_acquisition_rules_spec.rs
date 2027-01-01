verus! {
pub open spec fn receiver_candidate_parent_rule(candidate: &str, parent: &str, accepted: bool) -> bool {
    accepted <==> candidate@ == parent@
}

pub open spec fn receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind, accepted: bool) -> bool {
    accepted <==> (!(kind is RetireSandbox) && (expected is None || expected.unwrap()@ == durable@))
}

pub open spec fn reclaimed_receiver_rule<Claim>(confirmation: Confirmed<Claim>, claim: Option<Claim>) -> bool {
    &&& (claim is Some <==> (confirmation is Applied || confirmation is Replayed))
    &&& (confirmation matches Confirmed::Applied(written) ==> claim == Some(written))
    &&& (confirmation matches Confirmed::Replayed(written) ==> claim == Some(written))
}
}
