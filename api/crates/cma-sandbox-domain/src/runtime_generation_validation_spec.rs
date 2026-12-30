use crate::lease::lease_facts;

verus! {

pub open spec fn runtime_generation_record_rule(
    runtime: Option<&RuntimeBinding>,
    high_water: u64,
    reservation: Option<&SandboxRuntimeProvisionReservation>,
    lease: Option<&ActiveOpLease>,
    allowed: bool,
) -> bool {
    let binding_valid = runtime is Some && runtime->0.provision_generation is Some ==>
        0 < runtime->0.provision_generation->0 <= high_water;
    let reservation_valid = reservation is Some ==>
        runtime is None
            && reservation->0.generation == high_water && high_water > 0
            && lease is Some
            && (lease_facts(lease->0).1 is ReviveSandbox || lease_facts(lease->0).1 is UpdateSandboxImage)
            && lease_facts(lease->0).0 == reservation->0.operation_id@;
    allowed == (binding_valid && reservation_valid)
}

} // verus!
