use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rpc_id_spec.rs");

/// The typed JSON-RPC ID carried unchanged by requests and responses.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(untagged))]
pub enum RpcId {
    Int(i64),
    Str(String),
}

impl RpcId {
    /// Borrow the original string ID for a caller that uses a text key.
    // Rule — Return the full original string for string IDs and no text for integer IDs.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rpc_id_text_rule(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            Self::Int(_) => None,
        }
    }
}
