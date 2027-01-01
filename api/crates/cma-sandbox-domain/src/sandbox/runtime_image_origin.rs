//! The authority that selected the immutable image used at creation.

use super::{Sandbox, SandboxModelError};
use crate::released_lane::ReleasedLane;
use crate::sandbox::ProviderRequest;

pub use crate::retained_runtime_migration::SandboxRuntimeImageOrigin;

pub mod rules;
use rules::{
    managed_desktop_image, managed_desktop_runtime_is_confirmed, retained_image_origin_valid,
    retained_runtime_lane, selected_trigger_machine_image, RuntimeImageOriginView,
};

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: core — Select the original trigger image from the actual retained origin and image fields. | sandbox::runtime_image_origin::rules::selected_trigger_machine_image
    pub fn trigger_machine_image(&self) -> Option<&str> {
        selected_trigger_machine_image(self.runtime_image_origin_view())
    }

    // formal: core — A present retained lane identifies a managed image. | sandbox::runtime_image_origin::rules::retained_runtime_lane
    pub fn has_managed_runtime_image(&self) -> bool {
        self.managed_runtime_lane().is_some()
    }

    // formal: core — Select a lane from the stored image origin and profile image presence. | sandbox::runtime_image_origin::rules::retained_runtime_lane
    pub fn managed_runtime_lane(&self) -> Option<ReleasedLane> {
        retained_runtime_lane(
            self.lifecycle.runtime_image_origin,
            self.profile.content.runtime_image.as_deref(),
        )
    }

    // formal: core — Use the exact retained managed image tag. | sandbox::runtime_image_origin::rules::managed_desktop_image
    pub fn has_managed_desktop_image(&self) -> bool {
        managed_desktop_image(self.lifecycle.runtime_image_origin)
    }

    /// A retained version can be displayed even when it cannot establish the
    /// current runtime status after an interruption or during a transition.
    // formal: core — Check the stored origin, status, interruption and retained binding. | sandbox::runtime_image_origin::rules::managed_desktop_runtime_is_confirmed
    pub fn managed_desktop_runtime_confirmed(&self) -> bool {
        managed_desktop_runtime_is_confirmed(
            self.lifecycle.runtime_image_origin,
            self.status,
            self.lifecycle.interruption.is_some(),
            self.retained_runtime_binding(),
        )
    }

    // formal: core — Give the rule the original admission and immutable-image fields. | sandbox::runtime_image_origin::rules::retained_image_origin_valid
    pub fn validate_runtime_image_origin(&self) -> Result<(), SandboxModelError> {
        retained_image_origin_valid(self.runtime_image_origin_view())
    }

    // formal: no decision — Borrow the stored origin and image inputs.
    fn runtime_image_origin_view(&self) -> RuntimeImageOriginView<'_> {
        RuntimeImageOriginView {
            origin: &self.origin,
            recorded: self.lifecycle.runtime_image_origin,
            profile_image: self.profile.content.runtime_image.as_deref(),
            custom_runtime: self.lifecycle.custom_runtime.is_some(),
            trigger_image: self.lifecycle.trigger_machine_image.as_deref(),
        }
    }
}
