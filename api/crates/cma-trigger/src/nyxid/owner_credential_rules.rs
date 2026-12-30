//! Admit the result of the NyxID visitor credential lookup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_credential_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerCredentialRefusal {
    Missing,
    Unavailable(&'static str),
}

// Rule — Take the credential exactly as found. Distinguish an absent credential
// from a failed lookup, and use a fixed public detail for a failed lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_credential_result(lookup, result)))]
pub fn owner_credential<T, E>(lookup: Result<Option<T>, E>) -> Result<T, OwnerCredentialRefusal> {
    match lookup {
        Ok(Some(credential)) => Ok(credential),
        Ok(None) => Err(OwnerCredentialRefusal::Missing),
        Err(_) => Err(OwnerCredentialRefusal::Unavailable(
            "visitor credential lookup failed",
        )),
    }
}
