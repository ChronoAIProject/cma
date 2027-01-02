//! Decide whether a home receipt belongs to the request that allocated it.

use cma_runtime_wire::agent_sandbox::model::dns_label;
use cma_runtime_wire::home_volume::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_receipt_spec.rs");

/// The stored identity of one physical home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeReceiptIdentity<'a> {
    pub volume_id: &'a str,
    pub request_sha256: &'a str,
    pub storage_reference: &'a str,
    pub storage_generation: &'a str,
}

/// The volume, the digest and the layout of the request that allocated a home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeAllocation<'a, H> {
    pub request: H,
    pub volume_id: &'a str,
    pub request_sha256: &'a str,
    pub native: bool,
}

/// The native claim that a receipt retains with its storage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeHomeIdentity<'a, H> {
    pub home: H,
    pub pvc_uid: &'a str,
    pub sandbox_name: Option<&'a str>,
}

/// Why a receipt is refused, in the order of the checks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeReceiptRefusal {
    Allocation,
    MissingAuthority,
    Authority,
    Unassigned,
    LegacyAuthority,
}

/// Rule — A receipt names the volume and digest of its request, and only a native home has the claim of that request.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_receipt_has_one_answer(receipt, allocation, native, same_home),
    ensures home_receipt_rule(receipt, allocation, native, same_home, result),
))]
pub fn home_receipt_decision<H>(
    receipt: HomeReceiptIdentity<'_>,
    allocation: HomeAllocation<'_, H>,
    native: Option<NativeHomeIdentity<'_, H>>,
    same_home: impl FnOnce(H, H) -> bool,
) -> Result<(), HomeReceiptRefusal> {
    if receipt.volume_id != allocation.volume_id
        || receipt.request_sha256 != allocation.request_sha256
        || !identifier(receipt.storage_reference)
        || !identifier(receipt.storage_generation)
    {
        return Err(HomeReceiptRefusal::Allocation);
    }
    let native = match (allocation.native, native) {
        (true, Some(native)) => native,
        (true, None) => return Err(HomeReceiptRefusal::MissingAuthority),
        (false, Some(_)) => return Err(HomeReceiptRefusal::LegacyAuthority),
        (false, None) => return Ok(()),
    };
    if !same_home(native.home, allocation.request) || native.pvc_uid != receipt.storage_generation {
        return Err(HomeReceiptRefusal::Authority);
    }
    let Some(name) = assigned_sandbox_name(native.sandbox_name) else {
        return Err(HomeReceiptRefusal::Unassigned);
    };
    let storage = receipt.storage_reference.as_bytes();
    if home_storage_reference_matches(Some(name.as_bytes()), storage) {
        Ok(())
    } else {
        Err(HomeReceiptRefusal::Authority)
    }
}

/// Rule — Keep the exact prior diagnostic of each allocation receipt refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures home_receipt_refusal_detail_result(refusal, detail)))]
pub fn home_receipt_refusal_detail(refusal: HomeReceiptRefusal) -> &'static str {
    match refusal {
        HomeReceiptRefusal::Allocation => "home storage receipt does not match its allocation",
        HomeReceiptRefusal::MissingAuthority => "native home authority is missing",
        HomeReceiptRefusal::Authority => "native home authority does not match its allocation",
        HomeReceiptRefusal::Unassigned => "native home has no assigned Sandbox",
        HomeReceiptRefusal::LegacyAuthority => {
            "legacy home cannot change controller ownership mode"
        }
    }
}

/// Rule — A claim is assigned once it names a Sandbox with a valid DNS label.
#[cfg_attr(verus_keep_ghost, verus_spec(assigned => ensures assigned_sandbox_rule(name, assigned)))]
pub fn assigned_sandbox_name(name: Option<&str>) -> Option<&str> {
    let name = name?;
    if dns_label(name) {
        Some(name)
    } else {
        None
    }
}

/// Rule — The storage reference of a native home is its prefix with the exact assigned Sandbox name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_storage_reference_rule(assigned, storage, result)))]
pub fn home_storage_reference_matches(assigned: Option<&[u8]>, storage: &[u8]) -> bool {
    let Some(name) = assigned else {
        return false;
    };
    if storage.len() < 5 || storage.len() - 5 != name.len() {
        return false;
    }
    if storage[0] != b'h'
        || storage[1] != b'o'
        || storage[2] != b'm'
        || storage[3] != b'e'
        || storage[4] != b'-'
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            assigned == Some(name),
            storage.len() == name.len() + 5,
            storage@[0] == b'h',
            storage@[1] == b'o',
            storage@[2] == b'm',
            storage@[3] == b'e',
            storage@[4] == b'-',
            forall |i: int| 0 <= i < index ==> #[trigger] name@[i] == storage@[i + 5],
    ))]
    for index in 0..name.len() {
        if name[index] != storage[index + 5] {
            return false;
        }
    }
    true
}
