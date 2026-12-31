use serde::{Deserialize, Serialize};

use crate::runtime_update_records::valid_version;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxHomeRecovery {
    pub home_identity: String,
    pub source_generation: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub resume_pause: Option<SandboxRecoveryPause>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxRecoveryPause {
    pub notice: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl SandboxHomeRecovery {
    /// The recovery source must name the observed Home and a positive generation.
    #[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_recovery_source_matches(self, observed_identity, valid)))]
    pub fn source_matches(&self, observed_identity: &str) -> bool {
        self.home_identity.as_str() == observed_identity && self.source_generation != 0
    }

    /// The source may be at the high-water mark. A stored notice must be valid.
    #[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_recovery_position_valid(self, high_water, valid)))]
    pub fn position_is_valid(&self, high_water: u64) -> bool {
        if self.source_generation > high_water {
            return false;
        }
        match &self.resume_pause {
            Some(pause) => match &pause.notice {
                Some(notice) => valid_version(notice.as_str()),
                None => true,
            },
            None => true,
        }
    }
}
