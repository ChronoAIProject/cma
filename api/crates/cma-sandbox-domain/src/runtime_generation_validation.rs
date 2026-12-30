use crate::lease::{ActiveOpLease, MajorOpKind};
use crate::runtime_binding::RuntimeBinding;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_generation_validation_spec.rs");

/// Check the retained binding's generation and its exclusive reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures runtime_generation_record_rule(runtime, high_water, reservation, lease, allowed)))]
pub fn runtime_generation_record_allowed(
    runtime: Option<&RuntimeBinding>,
    high_water: u64,
    reservation: Option<&SandboxRuntimeProvisionReservation>,
    lease: Option<&ActiveOpLease>,
) -> bool {
    if let Some(runtime) = runtime {
        if let Some(generation) = runtime.provision_generation {
            if generation == 0 || generation > high_water {
                return false;
            }
        }
    }
    let Some(reservation) = reservation else {
        return true;
    };
    if runtime.is_some() || reservation.generation == 0 || reservation.generation != high_water {
        return false;
    }
    let Some(lease) = lease else {
        return false;
    };
    let observed = lease.observe();
    matches!(
        observed.kind,
        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
    ) && observed.id == reservation.operation_id.as_str()
}
