use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::runtime_generation_validation::{plan_runtime_adoption, runtime_generation_record_allowed, RuntimeAdoptionPlan};
use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
use cma_sandbox_domain::runtime_generation_validation::{runtime_boot_custody_allowed, RuntimeHomeCustody};
use vstd::prelude::*;

verus! {

pub fn check_runtime_generation_record(
    runtime: &RuntimeBinding,
    reservation: &SandboxRuntimeProvisionReservation,
    lease: &ActiveOpLease,
) {
    let coexist = runtime_generation_record_allowed(Some(runtime), 3, Some(reservation), Some(lease));
    assert(!coexist); // checks runtime_generation_record_rule with runtime_generation_validation_client::check_runtime_generation_record in runtime_generation_validation::runtime_generation_rejects_overlapping_or_unowned_reservations
    let unbound = runtime_generation_record_allowed(None, 0, None, None);
    let ownerless = runtime_generation_record_allowed(None, 3, Some(reservation), None);
    assert(unbound && !ownerless);
    let live = ActiveOpLease::successor(
        None, "recovery".to_owned(), MajorOpKind::ReviveSandbox, "member".to_owned(), 1,
    );
    if let Some(live) = live {
        let matching = SandboxRuntimeProvisionReservation { operation_id: "recovery".to_owned(), generation: 3 };
        let allowed = runtime_generation_record_allowed(None, 3, Some(&matching), Some(&live));
        assert(allowed);
    }
}

pub fn check_runtime_adoption(
    current: Option<&RuntimeBinding>, expected: &RuntimeBinding, generation: u64,
    observed_at: Option<u64>, high_water: u64, revision: u64,
) {
    let planned = plan_runtime_adoption(current, expected, generation, observed_at, high_water, revision);
    assert(match planned { RuntimeAdoptionPlan::Update { next_revision, .. } => next_revision as int == revision as int + 1, _ => true }); // checks runtime_adoption_rule with runtime_generation_validation_client::check_runtime_adoption in runtime_generation_validation::adoption_preserves_replay_and_requires_exact_binding_before_update
    assert(match planned {
        RuntimeAdoptionPlan::Update { generation_high_water, .. } => generation_high_water >= high_water && generation_high_water >= generation,
        _ => true,
    });
    let expected = RuntimeBinding { boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(), provision_generation: None, bound_at: "at".to_owned() };
    let exact = plan_runtime_adoption(Some(&expected), &expected, 3, Some(1), 5, 7);
    let invalid = plan_runtime_adoption(Some(&expected), &expected, 3, None, 5, 7);
    assert(exact == (RuntimeAdoptionPlan::Update { next_revision: 8, generation_high_water: 5 }) && invalid is Refuse);
}

pub fn check_runtime_boot_custody(
    runtime: &RuntimeBinding, released: bool, has_receipt: bool,
) {
    let allowed = runtime_boot_custody_allowed(Some(runtime), Some(RuntimeHomeCustody { released, has_receipt }));
    assert(allowed && runtime.boot_id is Some ==> !released && has_receipt); // checks runtime_boot_custody_rule with runtime_generation_validation_client::check_runtime_boot_custody in runtime_generation_validation::runtime_boot_requires_unreleased_home_receipt
    let valid_boot = runtime.valid_boot_id();
    assert(valid_boot && runtime.boot_id is Some ==> allowed == (!released && has_receipt));
    let historical = RuntimeBinding {
        boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: None, bound_at: "at".to_owned(),
    };
    let started = RuntimeBinding {
        boot_id: Some("00000000000000000000000000000001".to_owned()),
        runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: Some(1), bound_at: "at".to_owned(),
    };
    let legacy = runtime_boot_custody_allowed(Some(&historical), None);
    let detached = runtime_boot_custody_allowed(Some(&started), Some(RuntimeHomeCustody { released: true, has_receipt: true }));
    assert(legacy && !detached);
}

} // verus!
