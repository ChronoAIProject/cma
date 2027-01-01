verus! {

pub open spec fn runtime_canary_write_refusal_rule(
    failure: RuntimeCanaryWriteFailure, result: RuntimeCanaryRefusal,
) -> bool {
    match result {
        RuntimeCanaryRefusal::Closed => failure is Closed,
        RuntimeCanaryRefusal::Conflict => failure is Refused,
        RuntimeCanaryRefusal::Forbidden => failure is OwnerUnavailable,
        RuntimeCanaryRefusal::Unavailable => !(failure is Closed || failure is Refused || failure is OwnerUnavailable),
    }
}


pub open spec fn runtime_canary_dispatch_rule(redemption: RuntimeCanaryRedemption, result: RuntimeCanaryDispatch) -> bool {
    match result {
        RuntimeCanaryDispatch::Schedule(id) => redemption == RuntimeCanaryRedemption::Created(id),
        RuntimeCanaryDispatch::ResumeThenSchedule(id) => redemption == RuntimeCanaryRedemption::Retained(id),
    }
}


pub open spec fn runtime_canary_owner_rule(
    enabled: bool, owners: &[&str], owner: &str, result: bool,
) -> bool {
    result <==> (enabled && (exists|i: int| 0 <= i < owners@.len() && (#[trigger] owners@[i])@ == owner@))
}

pub open spec fn runtime_canary_release_index_rule(
    keys: &[&str], requested: &str, result: Option<usize>,
) -> bool {
    match result {
        None => forall|j: int| 0 <= j < keys@.len() ==> (#[trigger] keys@[j])@ != requested@,
        Some(index) => index < keys@.len() && keys@[index as int]@ == requested@
            && (forall|j: int| 0 <= j < index ==> (#[trigger] keys@[j])@ != requested@),
    }
}

pub open spec fn runtime_canary_release_rule(
    enabled: bool, owners: &[&str], owner: &str, keys: &[&str],
    requested: &str, result: Option<usize>,
) -> bool {
    let scope = runtime_canary_owner_rule(enabled, owners, owner, true);
    match result {
        None => !scope || runtime_canary_release_index_rule(keys, requested, None),
        Some(index) => scope && runtime_canary_release_index_rule(keys, requested, Some(index)),
    }
}


pub open spec fn runtime_canary_fresh_rule(
    lane: RuntimeCanaryLane, desktop: RuntimeCanaryDesktop, result: RuntimeCanaryFresh,
) -> bool {
    match result {
        RuntimeCanaryFresh::Admitted => lane is Agent || desktop is Available,
        RuntimeCanaryFresh::ProbeDesktop => lane is DebianDesktop && desktop is Unobserved,
        RuntimeCanaryFresh::Refused => lane is DebianDesktop && !(desktop is Available || desktop is Unobserved),
    }
}


pub open spec fn runtime_canary_redemption_open_rule(tasks_closed: bool, result: bool) -> bool {
    result <==> !tasks_closed
}

}
