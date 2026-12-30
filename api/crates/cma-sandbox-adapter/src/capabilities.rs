use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{AdapterError, RuntimeContractMismatch};

pub use cma_runtime_wire::capabilities::{AdapterCapabilities, RUNTIME_CONTRACT_LABEL};

pub use crate::runtime_versions::RUNTIME_CONTRACT_VERSION;

/// An admitted runtime contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeContract {
    V4,
}

impl RuntimeContract {
    /// Admit only the exact label supported by this control plane.
    // formal: core — Pass the image and label map to the contract check. | capabilities::RuntimeContract::from_image_labels
    pub fn admit(image: &str, labels: &BTreeMap<String, String>) -> Result<Self, AdapterError> {
        Self::from_image_labels(image, labels)
    }

    pub(crate) fn from_image_labels(
        image: &str,
        labels: &BTreeMap<String, String>,
    ) -> Result<Self, AdapterError> {
        let found = labels.get(RUNTIME_CONTRACT_LABEL);
        if found.map(String::as_str) == Some(RUNTIME_CONTRACT_VERSION) {
            Ok(Self::V4)
        } else {
            Err(Self::mismatch(image, RUNTIME_CONTRACT_VERSION, found))
        }
    }

    // formal: no decision — Copy the expected and observed image attributes into the typed mismatch.
    pub(crate) fn mismatch(image: &str, expected: &str, found: Option<&String>) -> AdapterError {
        RuntimeContractMismatch {
            image: image.to_owned(),
            expected: expected.to_owned(),
            found: found.cloned(),
        }
        .into()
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
        assert_eq!(RUNTIME_CONTRACT_VERSION, "4");
        for label in ["3", "04", "5", ""] {
            let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), label.into())]);
            let error = RuntimeContract::from_image_labels("runtime-fixture", &labels).unwrap_err();
            assert!(matches!(
                error,
                AdapterError::RuntimeContractMismatch(mismatch)
                    if mismatch.expected == "4" && mismatch.found.as_deref() == Some(label)
            ));
        }
        let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.into(), "4".into())]);
        let contract = RuntimeContract::from_image_labels("runtime-fixture", &labels).unwrap();
        assert_eq!(contract, RuntimeContract::V4);
        assert!(!contract.capabilities().snapshot);
    }
}
