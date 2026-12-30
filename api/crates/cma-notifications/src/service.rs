//! Commands and outcomes of the notification service.

use cma_types::{AgentId, SandboxId};
use serde::{Deserialize, Serialize};

use crate::rules::{AdminTarget, Audience};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_spec.rs");

/// Deliver to one registered subject or the broadcast cohort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAudience {
    Direct(String),
    Broadcast,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "recipient", rename_all = "snake_case")]
enum AdminAudienceWire {
    Direct(String),
    Broadcast,
}

impl Serialize for AdminAudience {
    // formal: no decision — Encode the audience tag and recipient unchanged.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Direct(recipient) => AdminAudienceWire::Direct(recipient.clone()),
            Self::Broadcast => AdminAudienceWire::Broadcast,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AdminAudience {
    // formal: no decision — Decode the audience tag and recipient unchanged.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AdminAudienceWire::deserialize(deserializer).map(|wire| match wire {
            AdminAudienceWire::Direct(recipient) => Self::Direct(recipient),
            AdminAudienceWire::Broadcast => Self::Broadcast,
        })
    }
}

/// Navigation uses known application destinations. The target still requires access.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum NotificationLink {
    Sandbox(SandboxId),
    Agent(AgentId),
    PlatformSettings,
}

/// An administrator supplies plain text and an optional typed destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminMessage {
    pub target: AdminAudience,
    pub text: String,
    pub link: Option<NotificationLink>,
}

/// A short-lived server record that binds the administrator and observed audience.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminPreview {
    pub id: String,
    pub recipients: u64,
    /// Unix seconds. At this timestamp the preview must be refreshed.
    pub expires_at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendError {
    Forbidden,
    Invalid,
    Reconfirm,
    NoRecipients,
    Conflict,
    Capacity,
    Unavailable,
    Corrupt,
}

impl AdminAudience {
    /// Borrow the request target before a registration cutoff is chosen.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_target_result(self, result)))]
    pub fn target(&self) -> AdminTarget<'_> {
        match self {
            Self::Direct(recipient) => AdminTarget::Direct(recipient.as_str()),
            Self::Broadcast => AdminTarget::Broadcast,
        }
    }

    /// Bind a broadcast to the observed registration cutoff, or retain the direct recipient.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_audience_result(self, cutoff, result)))]
    pub fn at(&self, cutoff: i64) -> Audience<'_> {
        match self {
            Self::Direct(recipient) => Audience::Direct(recipient.as_str()),
            Self::Broadcast => Audience::Broadcast(cutoff),
        }
    }
}
