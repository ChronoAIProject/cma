//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
