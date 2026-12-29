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
