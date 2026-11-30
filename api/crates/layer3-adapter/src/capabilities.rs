use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{AdapterError, RuntimeContractMismatch};

pub const RUNTIME_CONTRACT_LABEL: &str = "dev.chrono.cma.runtime-contract";
pub use crate::runtime_versions::RUNTIME_CONTRACT_VERSION;

/// Static abilities proved by a runtime contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterCapabilities {
    pub conversation: bool,
    pub snapshot: bool,
    pub per_agent_home: bool,
    pub steer: bool,
    pub interrupt: bool,
    pub usage: bool,
    pub resources: bool,
}

/// An admitted runtime contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeContract {
    V4,
}

impl RuntimeContract {
    const V4_LABEL: &'static str = "4";

    /// Admit only the exact label supported by this control plane.
    pub fn admit(image: &str, labels: &BTreeMap<String, String>) -> Result<Self, AdapterError> {
        let found = labels.get(RUNTIME_CONTRACT_LABEL);
        if found.map(String::as_str) == Some(Self::V4_LABEL) {
            Ok(Self::V4)
        } else {
            Err(RuntimeContractMismatch {
                image: image.to_string(),
                expected: Self::V4_LABEL.to_string(),
                found: found.cloned(),
            }
            .into())
        }
    }

    /// Capabilities are a property of the versioned contract, not an image name.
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
        assert_eq!(RUNTIME_CONTRACT_VERSION, RuntimeContract::V4_LABEL);
        for label in ["3", "04", "5", ""] {
            let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), label.into())]);
            let error = RuntimeContract::admit("runtime-fixture", &labels).unwrap_err();
            assert!(matches!(
                error,
                AdapterError::RuntimeContractMismatch(mismatch)
                    if mismatch.expected == "4" && mismatch.found.as_deref() == Some(label)
            ));
        }
        let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), "4".into())]);
        let contract = RuntimeContract::admit("runtime-fixture", &labels).unwrap();
        assert_eq!(contract, RuntimeContract::V4);
        assert!(!contract.capabilities().snapshot);
    }
}
