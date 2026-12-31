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

pub open spec fn observed_recovery_rule<Conversation, Receipt>(
    observed: Option<u64>, reserved: Option<&SandboxRuntimeProvisionReservation>, boot: Option<&String>,
    absent: bool, conversations: &[Conversation], source: u64, high_water: u64,
    receipt: Option<&Receipt>, result: bool,
) -> bool {
    result <==> match observed {
        None => true,
        Some(generation) => reserved is None && boot is None && absent && conversations@.len() == 0
            && source < generation <= high_water && (generation < high_water ==> receipt is Some),
    }
}

pub open spec fn reserved_recovery_rule<Conversation, Receipt>(
    reservation: Option<&SandboxRuntimeProvisionReservation>, predecessor: Option<&ActiveOpLease>,
    operation: Option<&ActiveOpLease>, boot: Option<&String>, absent: bool,
    conversations: &[Conversation], source: u64, high_water: u64,
    receipt: Option<&Receipt>, result: bool,
) -> bool {
    result <==> match reservation {
        None => predecessor is None,
        Some(reservation) => {
            let before = lease_facts(predecessor->Some_0);
            let after = lease_facts(operation->Some_0);
            &&& operation is Some && after.1 is UpdateSandboxImage
            &&& predecessor is Some && before.1 is ReviveSandbox && before.7 is Executing
            &&& before.0 == reservation.operation_id@ && before.0 != after.0
            &&& !crate::lease::lease_origin_rule(predecessor->Some_0, 0)
            &&& before.2 < u64::MAX
            &&& crate::lease::lease_origin_rule(operation->Some_0, (before.2 as int + 1) as u64)
            &&& boot is None && absent && conversations@.len() == 0
            &&& source < reservation.generation <= high_water
            &&& reservation.generation < high_water ==> receipt is Some
        },
    }
}

}
