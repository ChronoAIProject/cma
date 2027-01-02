verus! {

pub open spec fn prepared_owns_runtime_rule(state: WarmSandboxState, result: bool) -> bool {
    !result <==> state is Claimed || state is Retired
}

pub open spec fn prepared_counts_toward_target_rule(state: WarmSandboxState, result: bool) -> bool {
    !result <==> state is Claimed || state is Retiring || state is Retired
}

pub open spec fn prepared_work_completion_rule(
    state: WarmSandboxState, next: WarmSandboxState, result: bool,
) -> bool {
    let owned = !(state is Claimed || state is Retired);
    let step = (state is Preparing && next is Bootstrapping)
        || (state is Bootstrapping && next is Ready)
        || (state is Retiring && next is Retired);
    result <==> owned && (state == next || next is Retiring || step)
}

}
