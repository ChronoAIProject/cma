use crate::runtime_binding::runtime_boot_id_shape_rule;
use crate::lease::lease_facts;

use crate::runtime_binding::exact_runtime_binding_fields;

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

pub open spec fn runtime_adoption_rule(
    current: Option<&RuntimeBinding>, expected: &RuntimeBinding, generation: u64,
    observed_at: Option<u64>, high_water: u64, revision: u64, result: RuntimeAdoptionPlan,
) -> bool {
    let valid = current is Some
        && exact_runtime_binding_fields(current->0) == exact_runtime_binding_fields(expected)
        && generation > 0 && observed_at is Some;
    let remembers = expected.provision_generation == Some(generation);
    let can_write = expected.provision_generation is None && revision < u64::MAX;
    match result {
        RuntimeAdoptionPlan::Refuse => !(valid && (remembers || can_write)),
        RuntimeAdoptionPlan::Replay => valid && remembers,
        RuntimeAdoptionPlan::Update { generation_high_water, next_revision } => valid && can_write
            && next_revision as int == revision as int + 1
            && generation_high_water >= high_water && generation_high_water >= generation
            && (generation_high_water == high_water || generation_high_water == generation),
    }
}

pub open spec fn runtime_boot_custody_rule(
    runtime: Option<&RuntimeBinding>, home: Option<RuntimeHomeCustody>, allowed: bool,
) -> bool {
    let has_live_home = home is Some && home->0.has_receipt && !home->0.released;
    allowed == (runtime is Some ==>
        runtime_boot_id_shape_rule(runtime->0, true)
            && (runtime->0.boot_id is Some ==> has_live_home))
}

} // verus!
