//! Stored image pointer identifiers.

use crate::runtime_image::digest_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_pointer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures digest_identifier(value, r)))]
pub fn valid_digest(value: &str) -> bool {
    digest_bytes(value.as_bytes())
}
