//! Commands and outcomes of the notification service.

use cma_types::{AgentId, SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::rules::{AdminTarget, Audience};

/// Deliver to one registered subject or the broadcast cohort.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "recipient", rename_all = "snake_case")]
pub enum AdminAudience {
    Direct(SubjectId),
    Broadcast,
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
    // formal: no decision — Project the retained request variant and its recipient unchanged.
    pub(crate) fn target(&self) -> AdminTarget<'_> {
        match self {
            Self::Direct(recipient) => AdminTarget::Direct(recipient.as_str()),
            Self::Broadcast => AdminTarget::Broadcast,
        }
    }

    // formal: no decision — Attach the supplied registration cutoff to a broadcast.
    pub(crate) fn at(&self, cutoff: i64) -> Audience<'_> {
        match self {
            Self::Direct(recipient) => Audience::Direct(recipient.as_str()),
            Self::Broadcast => Audience::Broadcast(cutoff),
        }
    }
}
