use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::runtime_generation_validation::runtime_generation_record_allowed;
use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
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

} // verus!
