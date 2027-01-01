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
    let (digest, reference) = raw_receipt_inputs(
        allocation.request_sha256,
        || String::new(),
        || Ok::<String, ()>(String::new()),
    );
    let result = home_receipt_decision_with(
        receipt,
        allocation.request,
        allocation.volume_id,
        allocation.native,
        native,
        digest,
        same_home,
        reference,
    );
    match result {
        Ok(()) => Ok(()),
        Err(HomeReceiptCheckError::Refused(refusal)) => Err(refusal),
        Err(HomeReceiptCheckError::Provider(())) => Err(HomeReceiptRefusal::Authority),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpectedHomeDigest<'a, F> {
    Supplied(&'a str),
    Deferred(F),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeReceiptCheckError<E> {
    Refused(HomeReceiptRefusal),
    Provider(E),
}

/// Rule — Direct evidence uses the supplied digest and never installs a provider callback.
#[cfg_attr(verus_keep_ghost, verus_spec(inputs => ensures raw_receipt_inputs_rule(digest, inputs)))]
pub fn raw_receipt_inputs<D, R>(
    digest: &str,
    _digest_type: D,
    _reference_type: R,
) -> (ExpectedHomeDigest<'_, D>, Option<R>) {
    (ExpectedHomeDigest::Supplied(digest), None)
}

/// Rule — Decide the receipt from the original allocation and native claim;
/// consult the provider reference only after the request and PVC UID agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires observed_receipt_has_one_answer(receipt, requested, volume_id, native_layout, native, digest, same_home, reference),
    ensures observed_receipt_rule(receipt, requested, volume_id, native_layout, native, digest, same_home, reference, result),
))]
pub fn home_receipt_decision_with<'a, H, E, D, F, R>(
    receipt: HomeReceiptIdentity<'a>,
    requested: H,
    volume_id: &str,
    native_layout: bool,
    native: Option<NativeHomeIdentity<'a, H>>,
    digest: ExpectedHomeDigest<'a, D>,
    same_home: F,
    reference: Option<R>,
) -> Result<(), HomeReceiptCheckError<E>>
where
    D: FnOnce() -> String,
    F: FnOnce(H, H) -> bool,
    R: FnOnce() -> Result<String, E>,
{
    use HomeReceiptCheckError::Refused;

    if receipt.volume_id != volume_id {
        return Err(Refused(HomeReceiptRefusal::Allocation));
    }
    let digest_matches = match digest {
        ExpectedHomeDigest::Supplied(expected) => receipt.request_sha256 == expected,
        ExpectedHomeDigest::Deferred(read) => receipt.request_sha256 == read().as_str(),
    };
    if !digest_matches
        || !identifier(receipt.storage_reference)
        || !identifier(receipt.storage_generation)
    {
        return Err(Refused(HomeReceiptRefusal::Allocation));
    }
    let native = match (native_layout, native) {
        (true, Some(native)) => native,
        (true, None) => return Err(Refused(HomeReceiptRefusal::MissingAuthority)),
        (false, Some(_)) => return Err(Refused(HomeReceiptRefusal::LegacyAuthority)),
        (false, None) => return Ok(()),
    };
    if !same_home(native.home, requested) || native.pvc_uid != receipt.storage_generation {
        return Err(Refused(HomeReceiptRefusal::Authority));
    }
    let matches = match reference {
        Some(read) => match read() {
            Ok(observed) => observed.as_str() == receipt.storage_reference,
            Err(error) => return Err(HomeReceiptCheckError::Provider(error)),
        },
        None => {
            let Some(name) = assigned_sandbox_name(native.sandbox_name) else {
                return Err(Refused(HomeReceiptRefusal::Unassigned));
            };
            home_storage_reference_matches(
                Some(name.as_bytes()),
                receipt.storage_reference.as_bytes(),
            )
        }
    };
    if matches {
        Ok(())
    } else {
        Err(Refused(HomeReceiptRefusal::Authority))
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
