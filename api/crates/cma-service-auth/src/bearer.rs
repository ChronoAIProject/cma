use crate::service_key::prefix::has_key_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bearer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_token_rule(token@, require_key_prefix, result)))]
pub fn accepts_token(token: &[u8], require_key_prefix: bool) -> bool {
    !token.is_empty()
        && token.len() <= 16_384
        && token.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == visible_token_byte(*byte)))]
            |byte| (b'!'..=b'~').contains(byte),
        )
        && (!require_key_prefix || has_key_prefix(token))
}
