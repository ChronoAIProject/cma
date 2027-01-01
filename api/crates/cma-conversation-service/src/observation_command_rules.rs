//! Request admission and record selection for shared command observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_command_rules_spec.rs");

// Rule — The complete original response identifier must fit the inclusive byte window.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures response_read_id_rule(id@, allowed)))]
pub fn response_read_id(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= 256
}
