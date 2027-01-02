//! Validate retained Runtime authority and the writer hold of a checkpoint capture.

use crate::lease::{LeaseObservation, MajorOpKind};
use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};
use crate::status::SandboxStatus;
use cma_types::resource_access::digest_valid;
use cma_types::{contains_control, nonblank, seconds_from_rfc3339, trimmed};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_runtime_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeReservation<'a> {
    pub operation_id: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureLease<'a> {
    pub holder: &'a str,
    pub fence: u64,
    pub expires_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Capture<'a> {
    pub id: &'a str,
    pub started_at: &'a str,
    pub epoch: u64,
    pub runtime: &'a RuntimeBinding,
    pub next_fence: u64,
    pub ready_at: &'a str,
    pub lease: Option<CaptureLease<'a>>,
}

// Rule — Validate the retained boot and complete Runtime binding at the original timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_runtime_binding_result(binding, at, valid)))]
pub fn sandbox_runtime_binding(binding: &RuntimeBinding, at: &str) -> bool {
    binding.valid_boot_id()
        && !binding.runtime_id.as_str().is_empty()
        && binding.runtime_id.as_str().as_bytes().len() <= 512
        && trimmed(binding.runtime_id.as_str())
        && !contains_control(binding.runtime_id.as_str())
        && !binding.runtime_version.as_str().is_empty()
        && binding.runtime_version.as_str().as_bytes().len() <= 512
        && trimmed(binding.runtime_version.as_str())
        && !contains_control(binding.runtime_version.as_str())
        && binding.bound_at.as_str() == at
        && seconds_from_rfc3339(binding.bound_at.as_str()).is_some()
}

// Rule — Validate boot identity and return whether that identity requires an attached Home.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures sandbox_boot_home_result(runtime, required)))]
pub fn sandbox_boot_home(runtime: Option<&RuntimeBinding>) -> Result<bool, ()> {
    match runtime {
        Some(runtime) if !runtime.valid_boot_id() => Err(()),
        Some(runtime) => Ok(runtime.boot_id.is_some()),
        None => Ok(false),
    }
}

// Rule — Validate the recorded Runtime generation and any reservation against its original operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_generation_result(runtime, high_water, reservation, held, valid)))]
pub fn sandbox_generation(
    runtime: Option<&RuntimeBinding>,
    high_water: u64,
    reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>,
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
    match held {
        Some(lease) => {
            matches!(
                lease.kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            ) && lease.id == reservation.operation_id
        }
        None => false,
    }
}

// Rule — Validate the original capture holder, numbered fence and expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_capture_lease_result(lease, next_fence, valid)))]
pub fn sandbox_capture_lease(lease: Option<CaptureLease<'_>>, next_fence: u64) -> bool {
    match lease {
        Some(lease) => {
            nonblank(lease.holder)
                && lease.fence > 0
                && lease.fence < next_fence
                && seconds_from_rfc3339(lease.expires_at).is_some()
        }
        None => true,
    }
}

// Rule — A durable capture binds the exact live Runtime, original stamps and writer hold.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_capture_result(status, runtime, capture, valid)))]
pub fn sandbox_capture(
    status: SandboxStatus,
    runtime: Option<&RuntimeBinding>,
    capture: Option<Capture<'_>>,
) -> bool {
    let Some(capture) = capture else {
        return true;
    };
    digest_valid(capture.id)
        && seconds_from_rfc3339(capture.started_at).is_some()
        && capture.epoch > 0
        && match runtime {
            Some(runtime) => same_runtime_binding(runtime, capture.runtime),
            None => false,
        }
        && matches!(
            status,
            SandboxStatus::Active | SandboxStatus::Retiring | SandboxStatus::Failed
        )
        && capture.next_fence > 0
        && seconds_from_rfc3339(capture.ready_at).is_some()
        && sandbox_capture_lease(capture.lease, capture.next_fence)
}

// Rule — Check boot, require the original Home attachment when boot is present, then validate generation custody.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires generation_home_one_answer(runtime, attach),
    ensures sandbox_runtime_generation_result(runtime, high_water, reservation, held, attach, valid),
))]
pub fn sandbox_runtime_generation<A>(
    runtime: Option<&RuntimeBinding>,
    high_water: u64,
    reservation: Option<RuntimeReservation<'_>>,
    held: Option<&LeaseObservation<'_>>,
    attach: impl FnOnce() -> Option<A>,
) -> bool {
    match sandbox_boot_home(runtime) {
        Err(()) => return false,
        Ok(true) => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost original = attach; }
            let attachment = attach();
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if attachment is Some {
                    let home = attachment->Some_0;
                    assert(original.ensures((), Some(home)));
                    assert(exists |observed: A| #[trigger] original.ensures((), Some(observed)));
                }
            }
            if attachment.is_none() {
                return false;
            }
        }
        Ok(false) => {}
    }
    sandbox_generation(runtime, high_water, reservation, held)
}
