//! The authority that selected the immutable image used at creation.
use serde::{Deserialize, Serialize};

use super::{Sandbox, SandboxModelError, SandboxOrigin, SandboxStatus};
use crate::released_runtime::ReleasedLane;
use cma_sandbox_domain::runtime_image::{managed_image_lane, ImageLane, ImageOrigin};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxRuntimeImageOrigin {
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
}

impl Sandbox {
    pub fn trigger_machine_image(&self) -> Option<&str> {
        if matches!(self.origin, SandboxOrigin::Trigger { .. })
            && self.lifecycle.runtime_image_origin
                == Some(SandboxRuntimeImageOrigin::ManagedMachine)
            && self.profile.content.runtime_image.is_none()
            && self.lifecycle.custom_runtime.is_none()
        {
            self.lifecycle
                .trigger_machine_image
                .as_deref()
                .filter(|image| !image.is_empty())
        } else {
            None
        }
    }

    pub fn has_managed_runtime_image(&self) -> bool {
        self.managed_runtime_lane().is_some()
    }

    // formal: blocked — Pass the stored origin and whether the profile names an image. | cross-crate call | Decided by cma_sandbox_domain::runtime_image::managed_image_lane. Each origin and each lane keeps its own name. | sandbox::runtime_update_lifecycle_tests::an_image_names_its_lane_only_when_it_is_managed
    pub fn managed_runtime_lane(&self) -> Option<ReleasedLane> {
        let origin = self
            .lifecycle
            .runtime_image_origin
            .map(|origin| match origin {
                SandboxRuntimeImageOrigin::ManagedDesktop => ImageOrigin::ManagedDesktop,
                SandboxRuntimeImageOrigin::ManagedMachine => ImageOrigin::ManagedMachine,
                SandboxRuntimeImageOrigin::UserSelected => ImageOrigin::UserSelected,
            });
        managed_image_lane(origin, self.profile.content.runtime_image.is_some()).map(|lane| {
            match lane {
                ImageLane::Agent => ReleasedLane::Agent,
                ImageLane::Machine => ReleasedLane::Machine,
            }
        })
    }

    pub fn has_managed_desktop_image(&self) -> bool {
        matches!(
            self.lifecycle.runtime_image_origin,
            Some(
                SandboxRuntimeImageOrigin::ManagedDesktop
                    | SandboxRuntimeImageOrigin::ManagedMachine
            )
        )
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

    pub(super) fn validate_runtime_image_origin(&self) -> Result<(), SandboxModelError> {
        if self.lifecycle.trigger_machine_image.is_some() {
            return self
                .trigger_machine_image()
                .map(|_| ())
                .ok_or_else(|| SandboxModelError::invalid_value("sandbox.trigger_machine_image"));
        }
        if self.lifecycle.runtime_image_origin.is_some()
            && (!matches!(self.origin, SandboxOrigin::Lifecycle { .. })
                || self
                    .profile
                    .content
                    .runtime_image
                    .as_deref()
                    .is_none_or(str::is_empty)
                || (self.has_managed_desktop_image() && self.lifecycle.custom_runtime.is_some()))
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.runtime_image_origin",
            ));
        }
        Ok(())
    }
}
