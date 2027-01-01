verus! {

pub open spec fn prepared_home_origin_rule(sandbox: &str, origin: PreparedHomeOrigin<'_>) -> bool {
    origin.sandbox@ == sandbox@
        && origin.operation@ =~= "retire-prepared:"@ + sandbox@
        && origin.admitted == 1
        && origin.write == 1
}

pub open spec fn prepared_home_target_rule<'a, H, R>(
    request: &'a H, receipt: Option<PreparedHomeReceipt<'a, R>>, target: Option<PreparedHomeTarget<'a, H, R>>,
) -> bool {
    match target {
        None => receipt is None
            || receipt.unwrap().native is None
            || receipt.unwrap().native.unwrap().allocation is None,
        Some(target) => receipt matches Some(receipt)
            && receipt.native matches Some(native)
            && native.allocation == Some(target.allocation)
            && native.uid@ == target.uid@
            && target.request == request
            && target.receipt == receipt.receipt,
    }
}

pub open spec fn prepared_home_settlement_rule(observed: Option<OutboxStatus>, route: PreparedHomeSettlement) -> bool {
    match route {
        PreparedHomeSettlement::Insert => observed is None,
        PreparedHomeSettlement::AlreadySettled => observed == Some(OutboxStatus::Settled),
        PreparedHomeSettlement::UpdatePending => observed == Some(OutboxStatus::Pending),
        PreparedHomeSettlement::Superseded => observed == Some(OutboxStatus::GuardPending)
            || observed == Some(OutboxStatus::DeadLetter),
    }
}

pub open spec fn prepared_home_update_rule(count: u64, matched: bool) -> bool {
    matched <==> count == 1
}

pub open spec fn prepared_home_adopted_rule(found: bool, route: Option<PreparedAllocationFence>) -> bool {
    route == if found { Some(PreparedAllocationFence::Open) } else { None }
}

pub open spec fn prepared_home_reservation_rule(status: Option<&str>, fence: PreparedAllocationFence) -> bool {
    let closed = status is Some && (status.unwrap()@ == "retiring"@ || status.unwrap()@ == "retired"@);
    match fence {
        PreparedAllocationFence::Open => status is Some && !closed,
        PreparedAllocationFence::Fenced => closed,
        PreparedAllocationFence::Missing => status is None,
    }
}

}
