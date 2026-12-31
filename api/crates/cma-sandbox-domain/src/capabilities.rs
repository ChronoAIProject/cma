//! Runtime abilities expressed without provider-specific vocabulary.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capabilities_spec.rs");

/// One ability a runtime may advertise.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RuntimeCapability {
    Conversation,
    Snapshot,
    Steer,
    Interrupt,
    Usage,
    Resources,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "RuntimeCapability",
    rename = "RuntimeCapability",
    rename_all = "snake_case"
)]
enum RuntimeCapabilityWire {
    Conversation,
    Snapshot,
    Steer,
    Interrupt,
    Usage,
    Resources,
}

impl Serialize for RuntimeCapability {
    // formal: no decision — Serialize the same variant through its Serde remote definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RuntimeCapabilityWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for RuntimeCapability {
    // formal: no decision — Return the variant decoded by the Serde remote definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RuntimeCapabilityWire::deserialize(deserializer)
    }
}

/// A closed set of runtime abilities, used for advertisements and frozen grants.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeCapabilities(BTreeSet<RuntimeCapability>);

impl RuntimeCapabilities {
    /// Build a capability declaration.
    // formal: no decision — Keep every given ability once.
    pub fn new(values: impl IntoIterator<Item = RuntimeCapability>) -> Self {
        Self(values.into_iter().collect())
    }

    /// Whether the runtime advertises an ability.
    // formal: core — Pass the advertised abilities and the wanted one. | capabilities::is_offered
    pub fn supports(&self, capability: RuntimeCapability) -> bool {
        let offered: Vec<_> = self.iter().collect();
        is_offered(&offered, capability)
    }

    /// Iterate over the frozen grants in stable order.
    // formal: no decision — List the stored abilities in their order.
    pub fn iter(&self) -> impl Iterator<Item = RuntimeCapability> + '_ {
        self.0.iter().copied()
    }

    /// Refuse a request whose required abilities are absent.
    // formal: core — Stop consuming the requirements as soon as the checked membership test fails. | capabilities::is_offered
    pub fn require(
        &self,
        required: impl IntoIterator<Item = RuntimeCapability>,
    ) -> Result<(), RuntimeCapability> {
        let offered: Vec<_> = self.iter().collect();
        for capability in required {
            if !is_offered(&offered, capability) {
                return Err(capability);
            }
        }
        Ok(())
    }
}

// Rule — An ability is offered exactly when the list holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures offered_ability_rule(offered@, wanted, found)))]
pub fn is_offered(offered: &[RuntimeCapability], wanted: RuntimeCapability) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= offered@.len(), forall |i: int| 0 <= i < index ==> offered@[i] != wanted,
        decreases offered@.len() - index,
    ))]
    while index < offered.len() {
        if offered[index] as u8 == wanted as u8 {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A request is refused with its first required ability that is not offered.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures missing_ability_rule(offered@, required@, missing)))]
pub fn first_missing(
    offered: &[RuntimeCapability],
    required: &[RuntimeCapability],
) -> Option<RuntimeCapability> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= required@.len(), forall |i: int| 0 <= i < index ==> offered@.contains(#[trigger] required@[i]),
        decreases required@.len() - index,
    ))]
    while index < required.len() {
        if !is_offered(offered, required[index]) {
            return Some(required[index]);
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirement_reports_the_first_missing_ability() {
        let offered =
            RuntimeCapabilities::new([RuntimeCapability::Conversation, RuntimeCapability::Usage]);
        assert_eq!(
            offered.require([
                RuntimeCapability::Conversation,
                RuntimeCapability::Snapshot,
                RuntimeCapability::Usage,
            ]),
            Err(RuntimeCapability::Snapshot)
        );
    }
}
