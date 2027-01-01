//! Validated resource-capacity requests and deployment bounds.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_bounds_spec.rs");

/// CPU and memory requested from a runtime provider.
pub use crate::capacity_request::RequestedCapacity;

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl RequestedCapacity {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_request_rule(cpu_millis, memory_mib, result)))]
    pub fn new(cpu_millis: u32, memory_mib: u32) -> Result<Self, cma_types::CoreError> {
        match Self::nonzero(cpu_millis, memory_mib) {
            Some(request) => Ok(request),
            None => Err(cma_types::CoreError::InvalidRequest(
                "resource capacity must have non-zero CPU and memory".to_owned(),
            )),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl RequestedCapacity {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_request_rule(cpu_millis, memory_mib, result)))]
    pub fn nonzero(cpu_millis: u32, memory_mib: u32) -> Option<Self> {
        if cpu_millis == 0 || memory_mib == 0 {
            None
        } else {
            Some(Self {
                cpu_millis,
                memory_mib,
            })
        }
    }
}

/// Inclusive deployment bounds for one resource-capacity request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CapacityBounds {
    pub min_cpu_millis: u32,
    pub max_cpu_millis: u32,
    pub min_memory_mib: u32,
    pub max_memory_mib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl CapacityBounds {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_bounds_rule(min_cpu_millis, max_cpu_millis, min_memory_mib, max_memory_mib, result)))]
    pub fn new(
        min_cpu_millis: u32,
        max_cpu_millis: u32,
        min_memory_mib: u32,
        max_memory_mib: u32,
    ) -> Result<Self, cma_types::CoreError> {
        match Self::ordered(
            min_cpu_millis,
            max_cpu_millis,
            min_memory_mib,
            max_memory_mib,
        ) {
            Some(bounds) => Ok(bounds),
            None => Err(cma_types::CoreError::InvalidRequest(
                "capacity bounds require ordered, non-zero CPU and memory limits".to_owned(),
            )),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl CapacityBounds {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_bounds_rule(min_cpu_millis, max_cpu_millis, min_memory_mib, max_memory_mib, result)))]
    pub fn ordered(
        min_cpu_millis: u32,
        max_cpu_millis: u32,
        min_memory_mib: u32,
        max_memory_mib: u32,
    ) -> Option<Self> {
        if min_cpu_millis == 0
            || min_memory_mib == 0
            || min_cpu_millis > max_cpu_millis
            || min_memory_mib > max_memory_mib
        {
            return None;
        }
        Some(Self {
            min_cpu_millis,
            max_cpu_millis,
            min_memory_mib,
            max_memory_mib,
        })
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_check_rule(self, request, result)))]
    pub fn check(self, request: RequestedCapacity) -> Result<(), OutOfBounds> {
        if request.cpu_millis < self.min_cpu_millis || request.cpu_millis > self.max_cpu_millis {
            return Err(OutOfBounds {
                dimension: CapacityDimension::CpuMillis,
                requested: request.cpu_millis,
                minimum: self.min_cpu_millis,
                maximum: self.max_cpu_millis,
            });
        }
        if request.memory_mib < self.min_memory_mib || request.memory_mib > self.max_memory_mib {
            return Err(OutOfBounds {
                dimension: CapacityDimension::MemoryMib,
                requested: request.memory_mib,
                minimum: self.min_memory_mib,
                maximum: self.max_memory_mib,
            });
        }
        Ok(())
    }
}

/// Resource dimension that violated a deployment bound.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum CapacityDimension {
    CpuMillis,
    MemoryMib,
}

/// A request lies outside one inclusive resource bound.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(
    not(verus_keep_ghost),
    error("{dimension:?} request {requested} is outside {minimum}..={maximum}")
)]
pub struct OutOfBounds {
    pub dimension: CapacityDimension,
    pub requested: u32,
    pub minimum: u32,
    pub maximum: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_each_capacity_dimension() {
        let bounds = CapacityBounds::new(250, 4_000, 512, 8_192).unwrap();
        assert!(bounds
            .check(RequestedCapacity::new(1_000, 2_048).unwrap())
            .is_ok());
        assert_eq!(
            bounds
                .check(RequestedCapacity::new(125, 2_048).unwrap())
                .unwrap_err()
                .dimension,
            CapacityDimension::CpuMillis
        );
        assert!(CapacityBounds::new(0, 4_000, 512, 8_192).is_err());
        assert!(RequestedCapacity::new(1_000, 0).is_err());
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CapacityBounds { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CapacityBounds { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CapacityDimension { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CapacityDimension { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for OutOfBounds { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for OutOfBounds {}
