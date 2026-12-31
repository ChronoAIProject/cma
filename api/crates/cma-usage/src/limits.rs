//! Generic count limits used by later resource services.

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("limits_spec.rs");

/// Optional maximum number of live resources in one scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(transparent))]
pub struct CountLimit(pub Option<u32>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl CountLimit {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_count_limit_rule(maximum, result)))]
    pub fn new(maximum: Option<u32>) -> Result<Self, cma_types::CoreError> {
        match Self::nonzero(maximum) {
            Some(limit) => Ok(limit),
            None => Err(cma_types::CoreError::InvalidRequest(
                "a configured count limit must be greater than zero".to_owned(),
            )),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl CountLimit {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures count_limit_rule(maximum, result)))]
    pub fn nonzero(maximum: Option<u32>) -> Option<Self> {
        if maximum == Some(0) {
            None
        } else {
            Some(Self(maximum))
        }
    }

    // formal: no decision — Return the stored optional maximum.
    pub fn maximum(self) -> Option<u32> {
        self.0
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures count_admits_rule(self, current, additional, result)))]
    pub fn admits(self, current: u32, additional: u32) -> bool {
        match self.0 {
            None => true,
            Some(maximum) => crate::rules::bounded_add(
                u64::from(current),
                u64::from(additional),
                u64::from(maximum),
            )
            .is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_limits_are_unbounded_and_configured_limits_are_inclusive() {
        assert!(CountLimit::default().admits(u32::MAX, 1));
        let limit = CountLimit::new(Some(3)).unwrap();
        assert!(limit.admits(2, 1));
        assert!(!limit.admits(3, 1));
        assert_eq!(limit.maximum(), Some(3));
        assert!(CountLimit::new(Some(0)).is_err());
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CountLimit { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CountLimit { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
