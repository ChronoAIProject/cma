//! Definitions that move to `cma-core-store`.

pub(super) const OPERATION_PREFIX: &str = "runtime-canary/";

pub(super) const INTERNAL_KEY_BYTES: usize = 256;

pub(crate) fn is_reserved(key: &str) -> bool {
    key.len() == INTERNAL_KEY_BYTES && key.starts_with(OPERATION_PREFIX)
}
