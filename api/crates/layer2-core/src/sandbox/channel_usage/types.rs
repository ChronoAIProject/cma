//! Retained channel binding references and change records.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ChannelBindingReference {
    pub binding_id: String,
    pub bridge_id: String,
    pub partition_id: String,
    pub generation: u64,
    pub previous_binding_id: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ChannelUsageChange {
    Attach {
        binding: ChannelBindingReference,
    },
    Use {
        binding_id: String,
    },
    Detach {
        binding_id: String,
    },
    Replace {
        before_binding_id: String,
        binding: ChannelBindingReference,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ChannelBindingChangeReason {
    Attachment,
    Detachment,
    Reset,
    Rebind,
    AdministrativeIntervention,
    AcceptedCommand,
}
