//! Arithmetic for deployment-wide runtime-provider capacity.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_capacity_spec.rs");

use crate::capacity_request::RequestedCapacity;

/// Total resources the deployment may reserve from its provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct DeploymentCapacity {
    pub cpu_millis: u64,
    pub memory_mib: u64,
}

impl DeploymentCapacity {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admits_rule(self, reserved, request, result)))]
    pub fn admits(self, reserved: ReservedCapacity, request: RequestedCapacity) -> bool {
        crate::rules::bounded_add(
            reserved.cpu_millis,
            u64::from(request.cpu_millis),
            self.cpu_millis,
        )
        .is_some()
            && crate::rules::bounded_add(
                reserved.memory_mib,
                u64::from(request.memory_mib),
                self.memory_mib,
            )
            .is_some()
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures available_rule(self, reserved, result)))]
    pub fn available_after(self, reserved: ReservedCapacity) -> AvailableCapacity {
        AvailableCapacity {
            cpu_millis: self.cpu_millis.saturating_sub(reserved.cpu_millis),
            memory_mib: self.memory_mib.saturating_sub(reserved.memory_mib),
        }
    }
}

/// Resources already reserved by live provider allocations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReservedCapacity {
    pub resources: u64,
    pub cpu_millis: u64,
    pub memory_mib: u64,
}

impl ReservedCapacity {
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures include_rule(old(self), final(self), capacity)))]
    pub fn include(&mut self, capacity: RequestedCapacity) {
        self.resources = self.resources.saturating_add(1);
        self.cpu_millis = self
            .cpu_millis
            .saturating_add(u64::from(capacity.cpu_millis));
        self.memory_mib = self
            .memory_mib
            .saturating_add(u64::from(capacity.memory_mib));
    }
}

/// Deployment resources not consumed by known reservations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AvailableCapacity {
    pub cpu_millis: u64,
    pub memory_mib: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_uses_checked_two_dimensional_arithmetic() {
        let total = DeploymentCapacity {
            cpu_millis: 4_000,
            memory_mib: 8_192,
        };
        let mut reserved = ReservedCapacity::default();
        reserved.include(RequestedCapacity::new(3_000, 2_048).unwrap());
        assert!(total.admits(reserved, RequestedCapacity::new(1_000, 6_144).unwrap()));
        assert!(!total.admits(reserved, RequestedCapacity::new(1_001, 1_024).unwrap()));
        assert_eq!(
            total.available_after(reserved),
            AvailableCapacity {
                cpu_millis: 1_000,
                memory_mib: 6_144,
            }
        );
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for DeploymentCapacity { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for DeploymentCapacity { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReservedCapacity { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReservedCapacity { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AvailableCapacity { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AvailableCapacity { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
