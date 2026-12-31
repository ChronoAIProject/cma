use crate::rules::requirement_identity_result;

verus! {

pub open spec fn access_maybe_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn access_runtime_matches(expected: AccessRuntime<'_>, actual: AccessRuntime<'_>) -> bool {
    &&& access_maybe_text(actual.boot) == access_maybe_text(expected.boot)
    &&& actual.id@ == expected.id@
    &&& actual.version@ == expected.version@
    &&& actual.generation == expected.generation
    &&& actual.bound_at@ == expected.bound_at@
}

pub open spec fn access_operation_fence(operation: Option<(MajorOpKind, u64)>) -> u64 {
    match operation {
        Some((_, fence)) => fence,
        None => 0,
    }
}

pub open spec fn access_operation_in_flight(
    status: SandboxStatus, operation: Option<(MajorOpKind, u64)>,
) -> bool {
    match operation {
        None => false,
        Some((kind, _)) => match status {
            SandboxStatus::Provisioning => kind is ClaimPreparedSandbox || kind is ProvisionSandbox,
            SandboxStatus::Pausing => kind is PauseSandbox,
            SandboxStatus::Reviving => kind is ReviveSandbox,
            SandboxStatus::Rotating => kind is UpdateSandboxImage,
            SandboxStatus::Retiring => kind is RetireSandbox,
            _ => false,
        },
    }
}

pub open spec fn access_scope_update_result(
    expected: ApprovedAccessUpdate<'_>, observed: ObservedAccessUpdate<'_>, result: bool,
) -> bool {
    let previous = if expected.scope_revision is Some { expected.scope_revision->0 as int } else { 0 };
    result == (
        observed.runtime is Some
        && access_runtime_matches(expected.runtime, observed.runtime->0)
        && expected.operation_fence == Some(access_operation_fence(observed.operation))
        && !access_operation_in_flight(observed.status, observed.operation)
        && observed.scope is Some
        && {
            let scope = observed.scope->0;
            &&& scope.revision as int == previous + 1
            &&& scope.owner@ == expected.owner@
            &&& scope.generation_floor == expected.generation_floor
            &&& requirement_identity_result(expected.services, scope.services, true)
            &&& expected.connection is Some ==> (
                scope.connection is Some
                && scope.connection->0.service@ == expected.connection->0.service@
                && scope.connection->0.id@ == expected.connection->0.id@
            )
        }
    )
}

pub open spec fn access_update_evidence_result<T, E>(
    runtime: Option<T>, floor: Option<u64>, invalid: E, result: Result<(T, u64), E>,
) -> bool {
    &&& runtime is Some && floor is Some ==> result == Ok((runtime->0, floor->0))
    &&& (runtime is None || floor is None) ==> result == Err(invalid)
}

pub open spec fn access_delivery_result<T, E>(
    expected_agent: &str, expected_conversation: &str, floor: u64, observed: AccessDelivery<'_>,
    lease: Option<T>, conflict: E, result: Result<Option<T>, E>,
) -> bool {
    let ready =
        observed.status is Active
        && !observed.checkpoint && !observed.pending_credential && !observed.work_lease
        && observed.delivered && !observed.revocation_debt
        && observed.credential_generation is Some && observed.credential_generation->0 > floor
        && observed.agent@ == expected_agent@
        && access_maybe_text(observed.conversation) == Some(expected_conversation@)
        && observed.conversation_generation is Some && observed.conversation_generation->0 > 0;
    &&& !ready ==> result == Ok(None)
    &&& ready && lease is None ==> result == Err(conflict)
    &&& ready && lease is Some ==> result == Ok(lease)
}

}
