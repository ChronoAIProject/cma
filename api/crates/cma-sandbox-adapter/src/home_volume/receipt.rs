use cma_runtime_wire::home_volume::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeReceiptFields<'a> {
    pub volume_id: &'a str,
    pub request_digest: &'a str,
    pub storage_reference: &'a str,
    pub storage_generation: &'a str,
}

// Rule — Require an exact allocation ID and digest and valid storage identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_receipt_fields_rule(receipt, volume_id, request_digest, result)))]
pub fn home_receipt_fields_match(
    receipt: HomeReceiptFields<'_>,
    volume_id: &str,
    request_digest: &str,
) -> bool {
    receipt.volume_id == volume_id
        && receipt.request_digest == request_digest
        && identifier(receipt.storage_reference)
        && identifier(receipt.storage_generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeAuthorityRefusal {
    MissingNative,
    UnexpectedNative,
}

// Rule — A native home requires its original authority, and a legacy home cannot acquire native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_receipt_authority_rule(native, authority, result)))]
pub fn home_receipt_authority<T>(
    native: bool,
    authority: Option<&T>,
) -> Result<Option<&T>, HomeAuthorityRefusal> {
    match (native, authority) {
        (true, None) => Err(HomeAuthorityRefusal::MissingNative),
        (false, Some(_)) => Err(HomeAuthorityRefusal::UnexpectedNative),
        (_, authority) => Ok(authority),
    }
}
