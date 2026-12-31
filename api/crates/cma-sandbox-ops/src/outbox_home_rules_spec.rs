verus! {
use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn migrated_home_runtime_rule(
    recorded: (&str, &str), member: Option<(&str, &str)>, recorded_generation: Option<Option<u64>>, generation: u64, result: bool
) -> bool {
    result <==> (member.is_some() && member.unwrap().0@ == recorded.0@ && member.unwrap().1@ == recorded.1@
        && (recorded_generation.is_none() || recorded_generation == Some(Some(generation))))
}
pub open spec fn migrated_home_reservation_rule(operation: &str, recovered: Option<&str>, recorded: Option<u64>, generation: u64, result: bool) -> bool {
    result <==> (recovered.is_some() && recovered.unwrap()@ == operation@ && recorded == Some(generation))
}
pub open spec fn confirmed_home_allocation_rule(name: &str, uid: &str, recorded_name: Option<&str>, recorded_uid: &str, result: bool) -> bool {
    result <==> (recorded_name.is_some() && recorded_name.unwrap()@ == name@ && recorded_uid@ == uid@)
}
pub open spec fn home_dispatch_fence_rule(dispatch: (u64, &str), origin: (u64, &str), generation: u64, result: bool) -> bool {
    result <==> (0 < dispatch.0 <= origin.0 && (dispatch.0 == origin.0 ==> dispatch.1@ == origin.1@) && generation > 0)
}
pub open spec fn home_evidence_id_size_rule(evidence_id: &str, result: bool) -> bool {
    result <==> evidence_id.spec_bytes().len() <= 256
}
pub open spec fn home_finality_count_rule(targets: usize, evidence: usize, result: bool) -> bool {
    result <==> (targets as int == evidence as int && 0 < evidence)
}
pub open spec fn home_finality_evidence_rule<D, R>(
    target: HomeTargetKind, dispatched: Option<D>, reservation: Option<R>,
    result: HomeFinalityEvidence<D, R>,
) -> bool {
    match result {
        HomeFinalityEvidence::Confirmed =>
            target is Confirmed && dispatched is None && reservation is None,
        HomeFinalityEvidence::Dispatched(receipt) =>
            target is Dispatched && dispatched == Some(receipt) && reservation is None,
        HomeFinalityEvidence::Reservation(receipt) =>
            target is Reservation && dispatched is None && reservation == Some(receipt),
        HomeFinalityEvidence::Invalid =>
            (dispatched.is_some() != (target is Dispatched))
                || (reservation.is_some() != (target is Reservation)),
    }
}
pub open spec fn home_dispatch_authority_rule(original: bool, sandbox: bool, scope: bool, result: bool) -> bool {
    result <==> (original && sandbox && scope)
}
pub open spec fn home_delete_ack_rule(valid: bool, original: bool, operation: &str, debt_key: &str, result: bool) -> bool {
    result <==> (valid && original && operation@ == debt_key@)
}
pub open spec fn home_delete_finality_rule(valid: bool, exact_ack: bool, result: bool) -> bool {
    result <==> (valid && exact_ack)
}

pub open spec fn dispatched_home_route_rule<D, C>(
    target: DispatchedHomeTarget<D, C>, home_debt: bool, route: DispatchedHomeRoute<D, C>,
) -> bool {
    match target {
        DispatchedHomeTarget::Dispatched(original) => route == DispatchedHomeRoute::Known(original),
        DispatchedHomeTarget::Confirmed(original) => {
            if home_debt { route == DispatchedHomeRoute::ReadFailedCreate(original) }
            else { route is Refuse }
        },
        DispatchedHomeTarget::Reservation => route is Refuse,
    }
}

pub open spec fn home_delete_dispatch_rule<A>(
    retained: Option<A>, action: HomeDeleteDispatch<A>,
) -> bool {
    match action {
        HomeDeleteDispatch::Reuse(receipt) => retained == Some(receipt),
        HomeDeleteDispatch::RequestAndCheckpoint => retained is None,
    }
}

}
