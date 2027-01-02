//! The stable storage record of a prepared lane target.

use crate::warm_pool::WarmPoolLane;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_target_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures prepared_target_document_id_rule(lane, id)))]
pub fn prepared_target_document_id(lane: WarmPoolLane) -> &'static str {
    match lane {
        WarmPoolLane::Agent => "target",
        WarmPoolLane::Machine => "machine-target",
    }
}
