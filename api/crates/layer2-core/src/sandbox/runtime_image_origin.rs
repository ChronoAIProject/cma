//! The authority that selected the immutable image used at creation.
use serde::{Deserialize, Serialize};

use super::runtime_history_rules::{
    explicitly_managed_image, recorded_trigger_machine_image, validate_recorded_image_origin,
    ImageOriginRefusal, RecordedImageOrigin,
};
use super::{Sandbox, SandboxModelError, SandboxOrigin, SandboxStatus};
use crate::released_runtime::ReleasedLane;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxRuntimeImageOrigin {
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
}

impl Sandbox {
    // formal: open — Expose the original trigger image only under its recorded authority. | Sandbox image metadata | runtime_history_rules::recorded_trigger_machine_image consumes the untouched origin and image fields. | sandbox::runtime_image_origin::tests::stored_image_origin_preserves_trigger_precedence
    pub fn trigger_machine_image(&self) -> Option<&str> {
        recorded_trigger_machine_image(self.recorded_image_origin())
    }

    pub fn has_managed_runtime_image(&self) -> bool {
        self.managed_runtime_lane().is_some()
    }

    pub fn managed_runtime_lane(&self) -> Option<ReleasedLane> {
        match self.lifecycle.runtime_image_origin {
            Some(SandboxRuntimeImageOrigin::ManagedMachine) => Some(ReleasedLane::Machine),
            Some(SandboxRuntimeImageOrigin::ManagedDesktop) => Some(ReleasedLane::Agent),
            None if self.profile.content.runtime_image.is_none() => Some(ReleasedLane::Agent),
            Some(SandboxRuntimeImageOrigin::UserSelected) | None => None,
        }
    }

    pub fn has_managed_desktop_image(&self) -> bool {
        explicitly_managed_image(self.lifecycle.runtime_image_origin)
    }

    /// A retained version can be displayed even when it cannot establish the
    /// current runtime status after an interruption or during a transition.
    pub fn managed_desktop_runtime_confirmed(&self) -> bool {
        !self.has_managed_desktop_image()
            || (matches!(self.status, SandboxStatus::Active | SandboxStatus::Paused)
                && self.lifecycle.interruption.is_none()
                && self.retained_runtime_binding().is_some_and(|binding| {
                    binding.boot_id.is_some() && binding.provision_generation.is_some()
                }))
    }

    // formal: open — Qualify the trigger pin ahead of the ordinary explicit origin. | Sandbox image metadata | runtime_history_rules::validate_recorded_image_origin selects the exact original refusal. | sandbox::runtime_image_origin::tests::stored_image_origin_preserves_trigger_precedence
    pub(super) fn validate_runtime_image_origin(&self) -> Result<(), SandboxModelError> {
        validate_recorded_image_origin(self.recorded_image_origin()).map_err(
            |reason| match reason {
                ImageOriginRefusal::TriggerMachineImage => {
                    SandboxModelError::invalid_value("sandbox.trigger_machine_image")
                }
                ImageOriginRefusal::RuntimeImageOrigin => {
                    SandboxModelError::invalid_value("sandbox.runtime_image_origin")
                }
            },
        )
    }

    // formal: open — Project the original origin discriminant and borrow the saved image coordinates. | Sandbox origin and profile | The two tags come from the same stored origin. | sandbox::runtime_image_origin::tests::stored_image_origin_preserves_trigger_precedence
    fn recorded_image_origin(&self) -> RecordedImageOrigin<'_> {
        RecordedImageOrigin {
            trigger: matches!(self.origin, SandboxOrigin::Trigger { .. }),
            lifecycle: matches!(self.origin, SandboxOrigin::Lifecycle { .. }),
            explicit: self.lifecycle.runtime_image_origin,
            profile_image: self.profile.content.runtime_image.as_deref(),
            machine_image: self.lifecycle.trigger_machine_image.as_deref(),
            has_custom_runtime: self.lifecycle.custom_runtime.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_image_origin_preserves_trigger_precedence() {
        let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
        let invalid_trigger = SandboxModelError::invalid_value("sandbox.trigger_machine_image");
        let invalid_origin = SandboxModelError::invalid_value("sandbox.runtime_image_origin");
        sandbox.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
        sandbox.lifecycle.trigger_machine_image = Some("fixture-pin".into());
        assert_eq!(
            sandbox.validate_runtime_image_origin(),
            Err(invalid_trigger.clone())
        );
        sandbox.origin = SandboxOrigin::Trigger {
            launch_id: "fixture-launch".into(),
        };
        assert_eq!(sandbox.validate_runtime_image_origin(), Ok(()));
        assert_eq!(sandbox.trigger_machine_image(), Some("fixture-pin"));
        sandbox.profile.content.runtime_image = Some("other-pin".into());
        assert_eq!(
            sandbox.validate_runtime_image_origin(),
            Err(invalid_trigger)
        );
        sandbox.lifecycle.trigger_machine_image = None;
        assert_eq!(sandbox.validate_runtime_image_origin(), Err(invalid_origin));
        sandbox.origin = SandboxOrigin::Lifecycle {
            operation_id: "fixture-creation".into(),
        };
        assert_eq!(sandbox.validate_runtime_image_origin(), Ok(()));
    }
}
