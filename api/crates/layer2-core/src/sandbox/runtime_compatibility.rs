//! Read-only assessment of an exact Runtime image against release qualification.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::profiles::valid_runtime_image;
use crate::released_runtime::ReleasedLane;

#[path = "runtime_compatibility_manifest.rs"]
mod manifest;
pub use manifest::{CompatibilityManifest, CompatibilityManifestError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RuntimeCapability {
    ConversationWire,
    OwnedAttachment,
    DurableOutput,
    Browser,
    ResourcePreparation,
    ProcessRestart,
    WorkspaceRemoval,
}

const BASELINE: [RuntimeCapability; 3] = [
    RuntimeCapability::ConversationWire,
    RuntimeCapability::OwnedAttachment,
    RuntimeCapability::DurableOutput,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeOperation {
    Execution,
    Browser,
    ResourcePreparation,
    ProcessRestart,
    WorkspaceRemoval,
}

impl RuntimeOperation {
    fn feature(self) -> Option<RuntimeCapability> {
        match self {
            Self::Execution => None,
            Self::Browser => Some(RuntimeCapability::Browser),
            Self::ResourcePreparation => Some(RuntimeCapability::ResourcePreparation),
            Self::ProcessRestart => Some(RuntimeCapability::ProcessRestart),
            Self::WorkspaceRemoval => Some(RuntimeCapability::WorkspaceRemoval),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageAvailability<'a> {
    Unobserved,
    /// An unavailable-image outcome tied to the exact pinned image.
    Unavailable {
        image: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualificationTarget<'a> {
    pub agent_manager: &'a str,
    pub event_gateway: &'a str,
}

pub struct CompatibilityRequest<'a> {
    pub target: QualificationTarget<'a>,
    pub lane: ReleasedLane,
    pub epoch: NonZeroU32,
    pub pinned_image: Option<&'a str>,
    pub availability: ImageAvailability<'a>,
    pub operation: RuntimeOperation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityState {
    Supported,
    FeatureLimited,
    UpdateRequired,
    Unverifiable,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityReason {
    Qualified,
    CapabilityUnavailable,
    BelowMinimum,
    BaselineUnavailable,
    QualificationUnavailable,
    ImageUnknown,
    ImageUnavailable,
    ImageRevoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityAction {
    None,
    CheckAgain,
    ReviewUpdate,
}

/// The assessment describes one operation. Its action is advisory and carries
/// no update authority or live Runtime process proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CompatibilityAssessment {
    state: CompatibilityState,
    reason: CompatibilityReason,
    action: CompatibilityAction,
}

impl CompatibilityAssessment {
    pub fn state(self) -> CompatibilityState {
        self.state
    }

    pub fn reason(self) -> CompatibilityReason {
        self.reason
    }

    pub fn action(self) -> CompatibilityAction {
        self.action
    }
}

impl From<CompatibilityReason> for CompatibilityAssessment {
    fn from(reason: CompatibilityReason) -> Self {
        use CompatibilityAction as Action;
        use CompatibilityReason as Reason;
        use CompatibilityState as State;
        let (state, action) = match reason {
            Reason::Qualified => (State::Supported, Action::None),
            Reason::CapabilityUnavailable => (State::FeatureLimited, Action::ReviewUpdate),
            Reason::BelowMinimum | Reason::BaselineUnavailable => {
                (State::UpdateRequired, Action::ReviewUpdate)
            }
            Reason::QualificationUnavailable | Reason::ImageUnknown => {
                (State::Unverifiable, Action::CheckAgain)
            }
            Reason::ImageUnavailable => (State::Unverifiable, Action::ReviewUpdate),
            Reason::ImageRevoked => (State::Revoked, Action::ReviewUpdate),
        };
        Self {
            state,
            reason,
            action,
        }
    }
}

pub fn assess_runtime_compatibility(
    manifest: Option<&CompatibilityManifest>,
    request: CompatibilityRequest<'_>,
) -> CompatibilityAssessment {
    use CompatibilityReason as Reason;
    let Some(image) = request
        .pinned_image
        .filter(|image| valid_runtime_image(image))
    else {
        return Reason::ImageUnknown.into();
    };
    let Some(lane) = manifest.and_then(|manifest| manifest.lane(&request)) else {
        return Reason::QualificationUnavailable.into();
    };
    if lane.revoked.contains(image) {
        return Reason::ImageRevoked.into();
    }
    if request.availability == (ImageAvailability::Unavailable { image }) {
        return Reason::ImageUnavailable.into();
    }
    let Some(certified) = lane.images.get(image) else {
        return Reason::ImageUnknown.into();
    };
    // Workspace removal is independently qualified and can remain available
    // below the execution floor. It still needs live, boot-correlated proof.
    if request.operation != RuntimeOperation::WorkspaceRemoval {
        if certified
            .release
            .cmp_precedence(&lane.minimum_release)
            .is_lt()
        {
            return Reason::BelowMinimum.into();
        }
        if !certified.has_baseline() {
            return Reason::BaselineUnavailable.into();
        }
    }
    if request
        .operation
        .feature()
        .is_some_and(|feature| !certified.capabilities.contains(&feature))
    {
        return Reason::CapabilityUnavailable.into();
    }
    Reason::Qualified.into()
}

#[cfg(test)]
#[path = "runtime_compatibility_tests.rs"]
mod tests;
