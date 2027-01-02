//! Durable, bounded information explaining an unexpected runtime interruption.
use super::runtime_history_rules::interruption_record_valid;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxInterruptionCause {
    OutOfMemory,
    RuntimeRestarted,
    #[default]
    RuntimeUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxInterruption {
    pub cause: SandboxInterruptionCause,
    pub detected_at: String,
    pub memory_limit_mib: u32,
}

impl SandboxInterruption {
    // formal: open — Validate the recorded detection time and retained memory limit. | RFC3339 parser | runtime_history_rules::interruption_record_valid consumes the original parser result and limit. | sandbox::interruption::tests::interruption_keeps_the_original_invalid_field
    pub(super) fn validate(&self) -> Result<(), super::SandboxModelError> {
        if !interruption_record_valid(
            crate::seconds_from_rfc3339(&self.detected_at),
            self.memory_limit_mib,
        ) {
            return Err(super::SandboxModelError::invalid_value(
                "sandbox.interruption",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interruption_keeps_the_original_invalid_field() {
        let mut interruption = SandboxInterruption {
            cause: SandboxInterruptionCause::RuntimeUnavailable,
            detected_at: "2027-01-02T00:00:00Z".into(),
            memory_limit_mib: 1,
        };
        assert_eq!(interruption.validate(), Ok(()));
        interruption.memory_limit_mib = 0;
        assert_eq!(
            interruption.validate(),
            Err(super::super::SandboxModelError::invalid_value(
                "sandbox.interruption"
            )),
        );
        interruption.memory_limit_mib = 1;
        interruption.detected_at = "invalid".into();
        assert_eq!(
            interruption.validate(),
            Err(super::super::SandboxModelError::invalid_value(
                "sandbox.interruption"
            )),
        );
    }
}
