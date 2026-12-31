//! Qualification of the stored capacity recovery carrier key.

use crate::{
    rules::lower_hex_64, workspace_worker_store::scoped_evidence::lease_choice::removal_suffix,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_key_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_key_rule(key@, allowed)))]
pub fn recovery_carrier_key_matches(key: &[u8]) -> bool {
    let Some(suffix) = removal_suffix(key, b"capacity-recovery:") else {
        return false;
    };
    lower_hex_64(suffix)
}
