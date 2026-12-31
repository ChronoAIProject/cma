verus! {

pub open spec fn sandbox_operation_owns_work(
    status: SandboxStatus, kind: MajorOpKind, result: bool,
) -> bool {
    result == (
        (status is Provisioning && (kind is ClaimPreparedSandbox || kind is ProvisionSandbox))
        || (status is Pausing && kind is PauseSandbox)
        || (status is Reviving && kind is ReviveSandbox)
        || (status is Rotating && kind is UpdateSandboxImage)
        || (status is Retiring && kind is RetireSandbox)
    )
}

pub open spec fn provider_plan_object_rule(entries: Option<usize>, result: bool) -> bool {
    result <==> entries is Some && entries->Some_0 > 0
}

pub open spec fn provider_plan_bytes_rule(bytes: &[u8], result: bool) -> bool {
    result <==> bytes@.len() <= 65536
}

pub open spec fn provider_plan_inputs_rule<Plan>(
    required: bool, plan: &Plan, expected: &str, result: Option<(&Plan, &str)>,
) -> bool {
    result == if required { Some((plan, expected)) } else { None }
}

pub open spec fn provider_plan_matches_rule(computed: &str, stored: &str, result: bool) -> bool {
    result <==> computed@ == stored@
}

}
