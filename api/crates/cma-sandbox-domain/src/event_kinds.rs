//! Resource-neutral durable event vocabulary.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// A durable state edge without assumptions about the replacement aggregates.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum EventKind {
    Created,
    Updated,
    Deleted,
    PressureOpened {
        dimension: PressureDimension,
        occupancy_permille: u16,
    },
    PressureClosed {
        dimension: PressureDimension,
        peak_permille: u16,
        duration_seconds: u32,
    },
}

/// Resource dimension carried by a pressure edge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum PressureDimension {
    Cpu,
    Memory,
}
