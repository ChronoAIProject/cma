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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeAdoptionPlan {
    Refuse,
    Replay,
    Update {
        generation_high_water: u64,
        next_revision: u64,
    },
}

/// Plan an ordinary first-generation observation for the complete retained binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_adoption_rule(current, expected, generation, observed_at, high_water, revision, result)))]
pub fn plan_runtime_adoption(
    current: Option<&RuntimeBinding>,
    expected: &RuntimeBinding,
    generation: u64,
    observed_at: Option<u64>,
    high_water: u64,
    revision: u64,
) -> RuntimeAdoptionPlan {
    let Some(current) = current else {
        return RuntimeAdoptionPlan::Refuse;
    };
    if generation == 0
        || !crate::runtime_binding::same_runtime_binding(current, expected)
        || observed_at.is_none()
    {
        return RuntimeAdoptionPlan::Refuse;
    }
    if let Some(known) = expected.provision_generation {
        return if known == generation {
            RuntimeAdoptionPlan::Replay
        } else {
            RuntimeAdoptionPlan::Refuse
        };
    }
    match revision.checked_add(1) {
        Some(next_revision) => RuntimeAdoptionPlan::Update {
            generation_high_water: high_water.max(generation),
            next_revision,
        },
        None => RuntimeAdoptionPlan::Refuse,
    }
}

/// The retained Home coordinates that establish the presence of an attachment.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeHomeCustody {
    pub released: bool,
    pub has_receipt: bool,
}

/// Historical bindings can omit boot identity. A retained boot needs a live Home receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures runtime_boot_custody_rule(runtime, home, allowed)))]
pub fn runtime_boot_custody_allowed(
    runtime: Option<&RuntimeBinding>,
    home: Option<RuntimeHomeCustody>,
) -> bool {
    let Some(runtime) = runtime else {
        return true;
    };
    runtime.valid_boot_id()
        && (runtime.boot_id.is_none()
            || match home {
                Some(home) => !home.released && home.has_receipt,
                None => false,
            })
}
