//! Exact allocated resource-time quantities and their stored representation.

use crate::range::Range;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_amount_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allocation {
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "Allocation", deny_unknown_fields)]
struct AllocationWire {
    running: bool,
    cpu_millis: u32,
    memory_mib: u32,
    disk_gib: u32,
}

impl Serialize for Allocation {
    // formal: blocked — Project each measurement into its stored Serde field. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AllocationWire {
            running: self.running,
            cpu_millis: self.cpu_millis,
            memory_mib: self.memory_mib,
            disk_gib: self.disk_gib,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Allocation {
    // formal: blocked — Decode the stored Serde fields before projecting the measurement. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = AllocationWire::deserialize(deserializer)?;
        Ok(Self {
            running: wire.running,
            cpu_millis: wire.cpu_millis,
            memory_mib: wire.memory_mib,
            disk_gib: wire.disk_gib,
        })
    }
}

impl Allocation {
    /// Rule — Accrue exact resource-time fields over the interval, refusing any overflowing product.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_usage_rule(self, seconds, result)))]
    pub fn usage(&self, seconds: u64) -> Result<UsageTotals, UsageError> {
        let cpu_millis_seconds = u64::from(self.cpu_millis)
            .checked_mul(seconds)
            .ok_or(UsageError::Overflow)?;
        let memory_mib_seconds = u64::from(self.memory_mib)
            .checked_mul(seconds)
            .ok_or(UsageError::Overflow)?;
        let disk_gib_seconds = u64::from(self.disk_gib)
            .checked_mul(seconds)
            .ok_or(UsageError::Overflow)?;
        Ok(UsageTotals {
            uptime_seconds: if self.running { seconds } else { 0 },
            cpu_millis_seconds,
            memory_mib_seconds,
            disk_gib_seconds,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub uptime_seconds: u64,
    pub cpu_millis_seconds: u64,
    pub memory_mib_seconds: u64,
    pub disk_gib_seconds: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "UsageTotals", deny_unknown_fields)]
struct UsageTotalsWire {
    uptime_seconds: u64,
    cpu_millis_seconds: u64,
    memory_mib_seconds: u64,
    disk_gib_seconds: u64,
}

impl Serialize for UsageTotals {
    // formal: blocked — Project each measurement into its stored Serde field. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UsageTotalsWire {
            uptime_seconds: self.uptime_seconds,
            cpu_millis_seconds: self.cpu_millis_seconds,
            memory_mib_seconds: self.memory_mib_seconds,
            disk_gib_seconds: self.disk_gib_seconds,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for UsageTotals {
    // formal: blocked — Decode the stored Serde fields before projecting the measurement. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = UsageTotalsWire::deserialize(deserializer)?;
        Ok(Self {
            uptime_seconds: wire.uptime_seconds,
            cpu_millis_seconds: wire.cpu_millis_seconds,
            memory_mib_seconds: wire.memory_mib_seconds,
            disk_gib_seconds: wire.disk_gib_seconds,
        })
    }
}

impl UsageTotals {
    /// Rule — Preserve each usage field's sum or refuse when a field exceeds the storage range.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures totals_add_rule(self, other, result)))]
    pub fn checked_add(&self, other: &Self) -> Result<Self, UsageError> {
        Ok(Self {
            uptime_seconds: self
                .uptime_seconds
                .checked_add(other.uptime_seconds)
                .ok_or(UsageError::Overflow)?,
            cpu_millis_seconds: self
                .cpu_millis_seconds
                .checked_add(other.cpu_millis_seconds)
                .ok_or(UsageError::Overflow)?,
            memory_mib_seconds: self
                .memory_mib_seconds
                .checked_add(other.memory_mib_seconds)
                .ok_or(UsageError::Overflow)?,
            disk_gib_seconds: self
                .disk_gib_seconds
                .checked_add(other.disk_gib_seconds)
                .ok_or(UsageError::Overflow)?,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum UsageError {
    #[cfg_attr(not(verus_keep_ghost), error("invalid usage timestamp"))]
    InvalidTime,
    #[cfg_attr(not(verus_keep_ghost), error("usage quantity overflow"))]
    Overflow,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("usage observation conflicts with recorded ownership or sequence")
    )]
    Conflict,
}

/// The retained home's requested capacity and durable attachment state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeObservation {
    pub has_receipt: bool,
    pub released: bool,
    pub capacity_gib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_allocation_rule(terminal, has_runtime, cpu_millis, memory_mib, home, &result)))]
pub fn observed_allocation(
    terminal: bool,
    has_runtime: bool,
    cpu_millis: u32,
    memory_mib: u32,
    home: Option<HomeObservation>,
) -> Allocation {
    let running = has_runtime && !terminal;
    let disk_gib = match home {
        Some(home) if home.has_receipt && !home.released => home.capacity_gib,
        _ => 0,
    };
    Allocation {
        running,
        cpu_millis: if running { cpu_millis } else { 0 },
        memory_mib: if running { memory_mib } else { 0 },
        disk_gib,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_within_rule(allocation, stored, query, result)))]
pub fn usage_within(
    allocation: &Allocation,
    stored: Range,
    query: Range,
) -> Result<UsageTotals, UsageError> {
    if query.from > query.to {
        return Err(UsageError::InvalidTime);
    }
    allocation.usage(stored.intersect(query).seconds())
}
