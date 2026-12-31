verus! {

pub open spec fn recovery_candidate_rule(
    in_scope: bool,
    observed_sandbox: &str,
    routed_sandbox: &str,
    eligible: bool,
    result: bool,
) -> bool {
    result == ((in_scope, eligible, observed_sandbox@) == (true, true, routed_sandbox@))
}

pub open spec fn recovery_receiver_rule(
    placement: Option<RecoveryPlacement<'_>>,
    sandbox: &str,
    token: RecoveryReceiver<'_>,
    expected: RecoveryReceiver<'_>,
    result: bool,
) -> bool {
    let placement_identity = if placement.is_some() {
        Some((placement.unwrap().agent@, placement.unwrap().sandbox@))
    } else {
        None
    };
    let receiver_identity = (token.agent@, token.member@, token.protocol);
    result == (placement_identity == Some((expected.agent@, sandbox@))
        && receiver_identity == (expected.agent@, expected.member@, expected.protocol))
}

pub open spec fn retained_park_retirement_rule(
    consumed: bool,
    current: bool,
    result: RetainedParkRetirement,
) -> bool {
    ((result == RetainedParkRetirement::Continue) <==> !consumed)
        && ((result == RetainedParkRetirement::Confirm) <==> (consumed && current))
        && ((result == RetainedParkRetirement::KeepPending) <==> (consumed && !current))
}

pub open spec fn retained_park_wait_rule(attached: bool, pending: bool, result: bool) -> bool {
    !result == ((attached, pending) == (true, true))
}

}
