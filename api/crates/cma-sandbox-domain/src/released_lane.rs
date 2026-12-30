//! Retained release lane shared by Sandbox admission and Pools.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("released_lane_spec.rs");

/// The deployment-owned runtime lanes. Custom and Image Manager images are
/// never released defaults.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ReleasedLane {
    Agent,
    Machine,
}

impl ReleasedLane {
    /// Select from the caller's captured release without falling back across lanes.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lane_version(self, agent, machine, r)))]
    pub fn version_in<'a>(self, agent: &'a str, machine: Option<&'a str>) -> Option<&'a str> {
        let selected = match self {
            Self::Agent => Some(agent),
            Self::Machine => machine,
        };
        match selected {
            Some(version) if !version.is_empty() => Some(version),
            _ => None,
        }
    }
}

