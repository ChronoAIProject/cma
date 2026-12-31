/// The retained commit reader accepts 40 or 64 ASCII hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures workspace_commit_shape(value, valid)))]
pub fn valid_workspace_commit(value: &str) -> bool {
    let bytes = value.as_bytes();
    matches!(bytes.len(), 40 | 64)
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == workspace_hex_byte(*byte)))]
            |byte| byte.is_ascii_hexdigit(),
        )
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_commit_spec.rs");
