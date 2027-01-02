use serde::{Deserialize, Serialize};

use super::SandboxModelError;

/// Deployment execution policy pinned before a provisioning side effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisioningExecution {
    pub command_timeout_seconds: u64,
    pub total_timeout_seconds: u64,
    pub clone_depth: u32,
}

impl Default for ProvisioningExecution {
    fn default() -> Self {
        Self {
            command_timeout_seconds: 600,
            total_timeout_seconds: 1_800,
            clone_depth: 50,
        }
    }
}

impl ProvisioningExecution {
    // formal: blocked — Check the admitted command, total and clone values through the exact original bounds. | cross-crate rule and fixed model error | provisioning_execution_valid qualifies all three raw fields in their original order. | sandbox::execution::tests::provisioning_execution_uses_exact_original_bounds
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if !cma_sandbox_domain::bootstrap_inputs::provisioning_execution_valid(
            self.command_timeout_seconds,
            self.total_timeout_seconds,
            self.clone_depth,
        ) {
            return Err(SandboxModelError::invalid_value("provisioning.execution"));
        }
        Ok(())
    }

    pub fn validate_successor(
        current: Option<Self>,
        next: Option<Self>,
    ) -> Result<(), SandboxModelError> {
        if current.is_some() && current != next {
            return Err(SandboxModelError::invalid_value("provisioning.execution"));
        }
        next.map_or(Ok(()), |execution| execution.validate())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisioning_execution_uses_exact_original_bounds() {
        for (command_timeout_seconds, total_timeout_seconds, clone_depth, expected) in [
            (1, 1, 1, true),
            (600, 1_800, 1_000, true),
            (0, 1, 1, false),
            (601, 1_800, 1, false),
            (600, 599, 1, false),
            (600, 1_801, 1, false),
            (1, 1, 0, false),
            (1, 1, 1_001, false),
        ] {
            let execution = ProvisioningExecution {
                command_timeout_seconds,
                total_timeout_seconds,
                clone_depth,
            };
            assert_eq!(execution.validate().is_ok(), expected);
        }
    }
}
