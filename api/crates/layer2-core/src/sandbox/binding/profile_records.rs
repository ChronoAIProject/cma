use crate::profiles::{AgentProfileContent, SandboxProfileContent, WorkspaceProfileContent};
use crate::{ServiceId, SubjectId};
use serde::{Deserialize, Serialize};

pub(super) const VERIFIED_SENDER_CONTEXT: &str = "environment.verified_sender_context";

impl BindingProfilePlan {
    /// The existing negotiation list is also the retained opt-in policy. No new
    /// persisted field is needed, so previous readers can recover admitted work.
    pub fn verified_sender_context_enabled(&self) -> bool {
        self.honoured
            .iter()
            .any(|field| field == VERIFIED_SENDER_CONTEXT)
    }
}

/// CMA owns agent affinity. Gateway conversation identifiers remain transport context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAffinity {
    #[default]
    Conversation,
    SourceUser,
}

impl SessionAffinity {
    pub fn is_default(&self) -> bool {
        *self == Self::Conversation
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingFieldRefusal {
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingEnvironmentPlan {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_keep_alive: bool,
    pub sandbox: SandboxProfileContent,
    pub workspace: WorkspaceProfileContent,
}

impl BindingEnvironmentPlan {
    pub(super) fn include_baseline_services(&mut self, baseline: Vec<ServiceId>) {
        let routes = self.sandbox.agent_provider.connection_services();
        let services = &mut self.sandbox.service_scopes;
        // The profile's selected model route takes precedence over platform defaults.
        services.extend(
            baseline
                .into_iter()
                .filter(|service| !routes.contains(service.as_str())),
        );
        services.sort();
        services.dedup();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingProfilePlan {
    /// Caller configuration digest excluding independent input policies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_lifetime_seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "SessionAffinity::is_default")]
    pub session_affinity: SessionAffinity,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub organization_owned: bool,
    pub owner: SubjectId,
    pub name: String,
    pub profile_digest: String,
    pub environment: Option<BindingEnvironmentPlan>,
    pub agent: AgentProfileContent,
    pub honoured: Vec<String>,
    pub refused: Vec<BindingFieldRefusal>,
}

impl BindingProfilePlan {
    pub(super) fn configuration_digest(&self) -> &str {
        self.configuration_digest
            .as_deref()
            .unwrap_or(&self.profile_digest)
    }
    /// Waiting policy for newly admitted messages; retained commands keep their deadline.
    pub fn effective_queue_lifetime_seconds(&self) -> u32 {
        self.queue_lifetime_seconds.unwrap_or(300)
    }

    pub(super) fn refuse(&mut self, field: &str, reason: impl Into<String>) {
        self.refused.push(BindingFieldRefusal {
            field: field.into(),
            reason: reason.into(),
        });
    }
}
pub(super) fn valid_queue_lifetime(seconds: Option<u32>) -> bool {
    seconds.is_none_or(|seconds| (1..=86400).contains(&seconds))
}
