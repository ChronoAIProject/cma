use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::runtime_failure::RuntimeContractMismatch;

use crate::capabilities::{AdapterCapabilities, RUNTIME_CONTRACT_LABEL};

use crate::runtime_versions::RUNTIME_CONTRACT_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_contract_spec.rs");

/// An admitted runtime contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeContract {
    V4,
}

impl RuntimeContract {
    /// Admit only the exact label supported by this control plane.
    // formal: blocked — Read the exact supported label from the original image map and return its precise mismatch. | BTreeMap lookup and owned error construction | Apply the checked optional label rule to the original value and retain image, expected and found. | capabilities::runtime_contract_label_preserves_exact_identity
    pub fn admit(image: &str, labels: &BTreeMap<String, String>) -> Result<Self, RuntimeContractMismatch> {
        let found = labels.get(RUNTIME_CONTRACT_LABEL);
        if runtime_contract_label_matches(found.map(String::as_str), RUNTIME_CONTRACT_VERSION) {
            Ok(Self::V4)
        } else {
            Err(RuntimeContractMismatch {
                image: image.to_string(),
                expected: RUNTIME_CONTRACT_VERSION.to_string(),
                found: found.cloned(),
            })
        }
    }

    /// Capabilities are a property of the versioned contract, not an image name.
    // formal: no decision — Construct the sole V4 capability record with its original literal values.
    pub const fn capabilities(self) -> AdapterCapabilities {
        match self {
            Self::V4 => AdapterCapabilities {
                conversation: true,
                snapshot: false,
                per_agent_home: true,
                steer: true,
                interrupt: true,
                usage: true,
                resources: true,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_admission_requires_contract_four() {
        assert_eq!(RUNTIME_CONTRACT_VERSION, "4");
        for label in ["3", "04", "5", ""] {
            let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), label.into())]);
            let error = RuntimeContract::admit("runtime-fixture", &labels).unwrap_err();
            assert_eq!(error.image, "runtime-fixture");
            assert_eq!(error.expected, "4");
            assert_eq!(error.found.as_deref(), Some(label));
        }
        let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), "4".into())]);
        let contract = RuntimeContract::admit("runtime-fixture", &labels).unwrap();
        assert_eq!(contract, RuntimeContract::V4);
        assert!(!contract.capabilities().snapshot);
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_contract_label_rule(found, expected, result)))]
pub fn runtime_contract_label_matches(found: Option<&str>, expected: &str) -> bool {
    match found {
        Some(value) => value == expected,
        None => false,
    }
}
