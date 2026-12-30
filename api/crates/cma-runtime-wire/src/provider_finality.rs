#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_finality_spec.rs");

// Rule — Require 1 through 512 UTF-8 bytes, no control scalars and no whitespace at either edge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_finality_identifier_rule(value@)))]
pub fn identifier(value: &str) -> bool {
    crate::bounded_text::valid(value, 512, true)
}

// Rule — Require exactly 64 bytes, each an ASCII digit or lowercase a through f.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_finality_digest_rule(value.spec_bytes())))]
pub fn digest(value: &str) -> bool {
    crate::runtime_ledger_maintenance::valid_sha256(value)
}

use crate::{AdapterError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub fn provider_request_digest(value: &impl Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(|_| invalid())?;
    let mut digest = Sha256::new();
    digest.update(b"cma-provider-effect-v1\0");
    digest.update(bytes);
    Ok(format!("{:x}", digest.finalize()))
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("provider finality receipt has invalid bound identity".into())
}
