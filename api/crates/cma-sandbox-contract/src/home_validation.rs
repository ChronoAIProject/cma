//! Ordered validation of retained Home and native pool authority.

use crate::home_receipt::home_storage_reference_matches;
use crate::native_authority::{ClaimField, same_claim_fields};
use cma_runtime_wire::home_volume::HomeVolumeRequest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeReceiptCheck<'a, F> {
    pub validate: F,
    pub storage: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeHomeCheck<'a, F> {
    pub validate: F,
    pub cleaned: bool,
    pub assigned: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeValidationRefusal<E> {
    Request,
    Sandbox,
    Receipt,
    Native(E),
    Release,
    Storage,
}

// Rule — Validate the request, Sandbox, receipt, native pool, release and storage in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_checks_have_one_answer(request, receipt, native),
    ensures home_validation_rule(request, sandbox, receipt, native, released, result),
))]
pub fn validate_home_record<E, Q, T, N>(
    request: Q,
    sandbox: (&str, &str),
    receipt: Option<HomeReceiptCheck<'_, T>>,
    native: Option<NativeHomeCheck<'_, N>>,
    released: bool,
) -> Result<(), HomeValidationRefusal<E>>
where
    Q: FnOnce() -> bool,
    T: FnOnce() -> bool,
    N: FnOnce() -> Option<E>,
{
    if !request() {
        return Err(HomeValidationRefusal::Request);
    }
    if sandbox.0 != sandbox.1 {
        return Err(HomeValidationRefusal::Sandbox);
    }
    let storage = match receipt {
        Some(receipt) => {
            if !(receipt.validate)() {
                return Err(HomeValidationRefusal::Receipt);
            }
            Some(receipt.storage)
        }
        None => None,
    };
    if let Some(native) = native {
        if let Some(error) = (native.validate)() {
            return Err(HomeValidationRefusal::Native(error));
        }
        if released && !native.cleaned {
            return Err(HomeValidationRefusal::Release);
        }
        if let Some(storage) = storage {
            if !home_storage_reference_matches(native.assigned, storage) {
                return Err(HomeValidationRefusal::Storage);
            }
        }
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeClaimIdentity<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub assigned: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeClaimCheck<'a> {
    pub request_fields: Vec<ClaimField<'a>>,
    pub identity: NativeClaimIdentity<'a>,
    pub resource_version: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeCleanupCheck<'a, V> {
    pub validate: V,
    pub request_fields: Vec<ClaimField<'a>>,
    pub claim: Option<NativeClaimIdentity<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeHomeRefusal {
    Request,
    Home,
    ClaimRequest,
    ClaimIdentity,
    Cleanup,
    CleanupRequest,
    CleanupClaim,
    MissingCleanup,
}

// Rule — Preserve exact requested Home, retained Claim and cleanup authority, with the first failing validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires native_checks_have_one_answer(request, cleanup),
    ensures native_home_validation_rule(request, current, homes, claim, cleanup, cleaned, result),
))]
pub fn validate_native_home_record<'a, Q, V>(
    request: Q,
    current: Vec<ClaimField<'a>>,
    homes: (&HomeVolumeRequest, &HomeVolumeRequest),
    claim: Option<NativeClaimCheck<'a>>,
    cleanup: Option<NativeCleanupCheck<'a, V>>,
    cleaned: bool,
) -> Result<(), NativeHomeRefusal>
where
    Q: FnOnce() -> bool,
    V: FnOnce() -> bool,
{
    use cma_runtime_wire::home_request_equality::same_volume_request;

    if !request() {
        return Err(NativeHomeRefusal::Request);
    }
    if !same_volume_request(homes.0, homes.1) {
        return Err(NativeHomeRefusal::Home);
    }
    let retained = match claim {
        Some(claim) => {
            if !same_claim_fields(claim.request_fields.as_slice(), current.as_slice()) {
                return Err(NativeHomeRefusal::ClaimRequest);
            }
            let identity = claim.identity;
            if identity.name.is_empty()
                || identity.uid.is_empty()
                || claim.resource_version.is_empty()
                || matches!(identity.assigned, Some(name) if name.is_empty())
            {
                return Err(NativeHomeRefusal::ClaimIdentity);
            }
            Some(identity)
        }
        None => None,
    };
    if let Some(cleanup) = cleanup {
        if !(cleanup.validate)() {
            return Err(NativeHomeRefusal::Cleanup);
        }
        if !same_claim_fields(cleanup.request_fields.as_slice(), current.as_slice()) {
            return Err(NativeHomeRefusal::CleanupRequest);
        }
        if let Some(retained) = retained {
            let Some(observed) = cleanup.claim else {
                return Err(NativeHomeRefusal::CleanupClaim);
            };
            if observed.name != retained.name || observed.uid != retained.uid {
                return Err(NativeHomeRefusal::CleanupClaim);
            }
            if let Some(assigned) = retained.assigned {
                match observed.assigned {
                    Some(name) if name == assigned => {}
                    _ => return Err(NativeHomeRefusal::CleanupClaim),
                }
            }
        }
    } else if cleaned {
        return Err(NativeHomeRefusal::MissingCleanup);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementHomeOrigin<'a, R, C> {
    pub request: &'a R,
    pub claim: &'a C,
    pub assigned: Option<&'a str>,
    pub sandbox_uid: &'a str,
    pub pvc_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementHomeCleanup<'a, R, C> {
    pub request: &'a R,
    pub claim: &'a C,
    pub name: &'a str,
    pub sandbox_uid: &'a str,
    pub pvc_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementHomeRefusal {
    MissingOrigin,
    MissingName,
}

// Rule — Select the original request, Claim and one member, or refuse missing origin before missing name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_home_cleanup_rule(origin, result),
))]
pub fn retirement_home_cleanup<'a, R, C>(
    origin: Option<RetirementHomeOrigin<'a, R, C>>,
) -> Result<RetirementHomeCleanup<'a, R, C>, RetirementHomeRefusal> {
    let Some(origin) = origin else {
        return Err(RetirementHomeRefusal::MissingOrigin);
    };
    let Some(name) = origin.assigned else {
        return Err(RetirementHomeRefusal::MissingName);
    };
    Ok(RetirementHomeCleanup {
        request: origin.request,
        claim: origin.claim,
        name,
        sandbox_uid: origin.sandbox_uid,
        pvc_uid: origin.pvc_uid,
    })
}
