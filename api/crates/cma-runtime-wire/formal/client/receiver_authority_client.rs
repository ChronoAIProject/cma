use cma_runtime_wire::resource_execution_protocol::{self as inputs, ExecutionOperation};

verus! {
#[derive(Copy, Clone)]
pub enum Refusal {
    WrongVersion,
    BadWindow,
    WrongReceiver,
}

pub fn check_share_revisions(revisions: Option<(u64, u64)>) {
    let actual = inputs::validate_share_revisions(revisions, Refusal::BadWindow);
    let ghost expected = match revisions {
        Some((share, policy)) if policy < share => Err(Refusal::BadWindow),
        _ => Ok(()),
    };
    assert(actual == expected); // checks share_revision_rule with check_share_revisions in receiver_authority::member_and_share_boundaries_cover_generation_edges
}

pub fn check_member_audience(execution: bool, runtime: bool) {
    let actual = inputs::validate_member_audience(execution, runtime, Refusal::WrongReceiver);
    let ghost expected = if (execution && runtime) || (!execution && !runtime) {
        Ok(())
    } else {
        Err(Refusal::WrongReceiver)
    };
    assert(actual == expected); // checks member_audience_rule with check_member_audience in receiver_authority::member_and_share_boundaries_cover_generation_edges
}

pub fn check_barrier_request(protocol: u32, supported: u32, execution: bool, runtime: bool) {
    let actual = inputs::validate_barrier_request(protocol, supported, execution, runtime,
        Refusal::WrongVersion, Refusal::WrongReceiver);
    let ghost expected = if protocol == supported {
        if execution == runtime { Ok(()) } else { Err(Refusal::WrongReceiver) }
    } else {
        Err(Refusal::WrongVersion)
    };
    assert(actual == expected); // checks barrier_request_rule with check_barrier_request in receiver_authority::member_and_share_boundaries_cover_generation_edges
}

proof fn barrier_and_share_boundaries() {
    let invalid = Refusal::BadWindow;
    assert(inputs::share_revision_rule(None, invalid) == Ok(()));
    assert(inputs::share_revision_rule(Some((1, 1)), invalid) == Ok(()));
    assert(inputs::share_revision_rule(Some((2, 1)), invalid) == Err(invalid));
    assert(inputs::share_revision_rule(Some((9_223_372_036_854_775_807, 9_223_372_036_854_775_807)), invalid) == Ok(()));

    let audience = Refusal::WrongReceiver;
    let version = Refusal::WrongVersion;
    assert(inputs::member_audience_rule(true, true, audience) == Ok(()));
    assert(inputs::member_audience_rule(false, false, audience) == Ok(()));
    assert(inputs::member_audience_rule(true, false, audience) == Err(audience));
    assert(inputs::member_audience_rule(false, true, audience) == Err(audience));
    assert(inputs::barrier_request_rule(1, 1, false, false, version, audience) == Ok(()));
    assert(inputs::barrier_request_rule(1, 1, false, true, version, audience) == Err(audience));
    assert(inputs::barrier_request_rule(2, 1, false, true, version, audience) == Err(version));
}


pub fn check_execution_capability(operation: ExecutionOperation) {
    let actual = inputs::execution_capability(operation, 17u8, 23u8, 35u8);
    let ghost expected = match operation {
        ExecutionOperation::Prompt | ExecutionOperation::RecoverablePrompt | ExecutionOperation::Steer => 17u8,
        ExecutionOperation::PermissionAnswer => 23u8,
        ExecutionOperation::Configure | ExecutionOperation::ContextChange => 35u8,
    };
    assert(actual == expected); // checks execution_capability_rule with check_execution_capability in receiver_authority::execution_and_release_use_separate_audiences_and_grant_revisions
}

proof fn execution_capability_boundaries() {
    use ExecutionOperation::*;
    assert(inputs::execution_capability_rule(Prompt, 17u8, 23u8, 35u8) == 17);
    assert(inputs::execution_capability_rule(RecoverablePrompt, 17u8, 23u8, 35u8) == 17);
    assert(inputs::execution_capability_rule(Steer, 17u8, 23u8, 35u8) == 17);
    assert(inputs::execution_capability_rule(PermissionAnswer, 17u8, 23u8, 35u8) == 23);
    assert(inputs::execution_capability_rule(Configure, 17u8, 23u8, 35u8) == 35);
    assert(inputs::execution_capability_rule(ContextChange, 17u8, 23u8, 35u8) == 35);
}

}
