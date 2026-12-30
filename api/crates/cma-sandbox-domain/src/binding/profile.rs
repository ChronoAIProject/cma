use crate::profiles::{AgentProfileContent, SandboxProfileContent, WorkspaceProfileContent};
use cma_types::{ServiceId, SubjectId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_spec.rs");

pub const VERIFIED_SENDER_CONTEXT: &str = "environment.verified_sender_context";

impl BindingProfilePlan {
    /// The existing negotiation list is also the retained opt-in policy. No new
    /// persisted field is needed, so previous readers can recover admitted work.
    // formal: open — Prove membership of the exact retained negotiation field.
    pub fn verified_sender_context_enabled(&self) -> bool {
        self.honoured
            .iter()
            .any(|field| field == VERIFIED_SENDER_CONTEXT)
    }
}

/// CMA owns agent affinity. Gateway conversation identifiers remain transport context.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SessionAffinity {
    #[default]
    Conversation,
    SourceUser,
}

impl SessionAffinity {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_default_affinity_rule(*self, result)))]
    pub fn is_default(&self) -> bool {
        matches!(self, Self::Conversation)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingFieldRefusal {
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingEnvironmentPlan {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub always_keep_alive: bool,
    pub sandbox: SandboxProfileContent,
    pub workspace: WorkspaceProfileContent,
}

impl BindingEnvironmentPlan {
    // formal: open — Prove model-route precedence and the exact sorted service set.
    pub fn include_baseline_services(&mut self, baseline: Vec<ServiceId>) {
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

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingProfilePlan {
    /// Caller configuration digest excluding independent input policies.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub configuration_digest: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub queue_lifetime_seconds: Option<u32>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "SessionAffinity::is_default")
    )]
    pub session_affinity: SessionAffinity,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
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
    // formal: core — Forward the exact optional and legacy digest text.
    pub fn configuration_digest(&self) -> &str {
        retained_configuration_digest(self.configuration_digest.as_deref(), &self.profile_digest)
    }
    /// Waiting policy for newly admitted messages; retained commands keep their deadline.
    // formal: core — Forward the exact retained optional lifetime.
    pub fn effective_queue_lifetime_seconds(&self) -> u32 {
        effective_binding_queue_lifetime(self.queue_lifetime_seconds)
    }

    // formal: open — Prove the refusal appends its exact field and reason.
    pub fn refuse(&mut self, field: &str, reason: impl Into<String>) {
        self.refused.push(BindingFieldRefusal {
            field: field.into(),
            reason: reason.into(),
        });
    }
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_queue_lifetime_rule(seconds, result)))]
pub fn valid_queue_lifetime(seconds: Option<u32>) -> bool {
    match seconds {
        Some(seconds) => (1..=86_400).contains(&seconds),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_effective_queue_rule(seconds, result)))]
pub fn effective_binding_queue_lifetime(seconds: Option<u32>) -> u32 {
    seconds.unwrap_or(300)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_configuration_digest_rule(configuration, legacy, result)))]
pub fn retained_configuration_digest<'a>(
    configuration: Option<&'a str>,
    legacy: &'a str,
) -> &'a str {
    configuration.unwrap_or(legacy)
}
