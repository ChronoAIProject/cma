use crate::profiles::{AgentProfileContent, SandboxProfileContent, WorkspaceProfileContent};
use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_types::{ServiceId, SubjectId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_equality_spec.rs");
use crate::profiles::{
    agent::same_agent_profile,
    sandbox::same_sandbox_profile,
    workspace::{same_location_text, same_workspace_profile},
};

pub use super::profile_rules::{
    effective_binding_queue_lifetime, retained_configuration_digest, valid_queue_lifetime,
    SessionAffinity,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const VERIFIED_SENDER_CONTEXT: &str = "environment.verified_sender_context";

impl BindingProfilePlan {
    /// The existing negotiation list is also the retained opt-in policy. No new
    /// persisted field is needed, so previous readers can recover admitted work.
    #[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures binding_sender_context_rule(self, enabled)))]
    pub fn verified_sender_context_enabled(&self) -> bool {
        self.honoured.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(enabled: bool => ensures enabled == (field@ == VERIFIED_SENDER_CONTEXT@)))]
            |field: &String| field.as_str() == VERIFIED_SENDER_CONTEXT,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingFieldRefusal {
    pub field: String,
    pub reason: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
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
    // formal: open — The model-route filter is verified; the sorted unique union still needs qualification.
    pub fn include_baseline_services(&mut self, baseline: Vec<ServiceId>) {
        let routes = self.sandbox.agent_provider.connection_services();
        let services = &mut self.sandbox.service_scopes;
        // The profile's selected model route takes precedence over platform defaults.
        services.extend(
            baseline
                .into_iter()
                .filter(|service| is_baseline_integration_service(service, routes)),
        );
        services.sort();
        services.dedup();
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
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

    // formal: core — Convert the caller's reason once and append the exact refusal. | binding::profile::append_binding_refusal
    pub fn refuse(&mut self, field: &str, reason: impl Into<String>) {
        append_binding_refusal(&mut self.refused, field, reason.into());
    }
}

impl PartialEq for BindingEnvironmentPlan {
    // formal: core — Compare both retained environment profiles and the exact keepalive flag. | same_binding_environment
    fn eq(&self, other: &Self) -> bool {
        same_binding_environment(self, other)
    }
}

impl PartialEq for BindingProfilePlan {
    // formal: core — Compare the retained profile and ordered negotiation without projection. | same_binding_profile
    fn eq(&self, other: &Self) -> bool {
        same_binding_profile(self, other)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_environment_equality_rule(left, right, equal)))]
pub fn same_binding_environment(
    left: &BindingEnvironmentPlan,
    right: &BindingEnvironmentPlan,
) -> bool {
    left.always_keep_alive == right.always_keep_alive
        && same_sandbox_profile(&left.sandbox, &right.sandbox)
        && same_workspace_profile(&left.workspace, &right.workspace)
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_negotiation_equality_rule(left_honoured, right_honoured, left_refused, right_refused, equal)))]
pub fn same_binding_negotiation(
    left_honoured: &[String],
    right_honoured: &[String],
    left_refused: &[BindingFieldRefusal],
    right_refused: &[BindingFieldRefusal],
) -> bool {
    if left_honoured.len() != right_honoured.len() || left_refused.len() != right_refused.len() {
        return false;
    }
    let mut honour = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant honour <= left_honoured.len(),
            left_honoured.len() == right_honoured.len(),
            left_refused.len() == right_refused.len(),
            forall|i: int| 0 <= i < honour ==> #[trigger] left_honoured@[i]@ == right_honoured@[i]@,
        decreases left_honoured.len() - honour,
    ))]
    while honour < left_honoured.len() {
        if left_honoured[honour].as_str() != right_honoured[honour].as_str() {
            return false;
        }
        honour += 1;
    }

    let mut refusal = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant refusal <= left_refused.len(),
            left_refused.len() == right_refused.len(),
            honoured_fields_match(left_honoured@, right_honoured@),
            forall|i: int| 0 <= i < refusal ==> #[trigger] refusal_identity(&left_refused@[i]) == refusal_identity(&right_refused@[i]),
        decreases left_refused.len() - refusal,
    ))]
    while refusal < left_refused.len() {
        let before = &left_refused[refusal];
        let after = &right_refused[refusal];
        if before.field.as_str() != after.field.as_str()
            || before.reason.as_str() != after.reason.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(refusal_identity(&left_refused@[refusal as int])
                    != refusal_identity(&right_refused@[refusal as int]));
            }
            return false;
        }
        refusal += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures binding_profile_equality_rule(left, right, equal)))]
pub fn same_binding_profile(left: &BindingProfilePlan, right: &BindingProfilePlan) -> bool {
    let same_environment = match (&left.environment, &right.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    same_environment
        && left.organization_owned == right.organization_owned
        && left.owner.as_str() == right.owner.as_str()
        && left.name.as_str() == right.name.as_str()
        && left.profile_digest.as_str() == right.profile_digest.as_str()
        && same_location_text(&left.configuration_digest, &right.configuration_digest)
        && left.queue_lifetime_seconds == right.queue_lifetime_seconds
        && left.session_affinity as u8 == right.session_affinity as u8
        && same_agent_profile(&left.agent, &right.agent)
        && same_binding_negotiation(
            &left.honoured,
            &right.honoured,
            &left.refused,
            &right.refused,
        )
}

/// Compare the five settings that are pinned while reconfiguring a binding.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retained_runtime_configuration_rule(original, requested, equal)))]
pub fn same_retained_runtime_configuration(
    original: &BindingProfilePlan,
    requested: &BindingProfilePlan,
) -> bool {
    let environment_matches = match (&original.environment, &requested.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    environment_matches
        && same_agent_profile(&original.agent, &requested.agent)
        && original.session_affinity as u8 == requested.session_affinity as u8
        && original.owner.as_str() == requested.owner.as_str()
        && original.organization_owned == requested.organization_owned
}

/// Return the first changed version only when the original skill list is still addressed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_retained_skill_update_rule(original, requested, result)))]
pub fn first_retained_skill_update(
    original: &BindingProfilePlan,
    requested: &BindingProfilePlan,
) -> Option<(String, String, String)> {
    let environment_matches = match (&original.environment, &requested.environment) {
        (None, None) => true,
        (Some(left), Some(right)) => same_binding_environment(left, right),
        _ => false,
    };
    let current = &original.agent;
    let proposed = &requested.agent;
    if !environment_matches
        || original.session_affinity as u8 != requested.session_affinity as u8
        || original.owner.as_str() != requested.owner.as_str()
        || original.organization_owned != requested.organization_owned
        || current.isolated_agent != proposed.isolated_agent
        || !same_location_text(&current.model, &proposed.model)
        || current.thinking_effort as u8 != proposed.thinking_effort as u8
        || current.permission_level as u8 != proposed.permission_level as u8
        || current.system_prompt.as_str() != proposed.system_prompt.as_str()
        || current.skills.len() != proposed.skills.len()
    {
        return None;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= original.agent.skills.len(),
            original.agent.skills.len() == requested.agent.skills.len(),
            skill_update_settings_match(original, requested),
            forall|i: int| 0 <= i < index ==> skill_update_slot_matches(&original.agent, &requested.agent, i),
        decreases original.agent.skills.len() - index,
    ))]
    while index < original.agent.skills.len() {
        let installed = &original.agent.skills[index];
        let desired = &requested.agent.skills[index];
        if installed.source as u8 != desired.source as u8
            || installed.id.as_str() != desired.id.as_str()
        {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!skill_update_slot_matches(&original.agent, &requested.agent, index as int));
                assert(!skill_update_slots_match(&original.agent, &requested.agent));
                assert(first_retained_skill_update_rule(original, requested, None));
            }
            return None;
        }
        index += 1;
    }

    #[cfg(verus_keep_ghost)]
    proof! {
        assert(skill_update_slots_match(&original.agent, &requested.agent));
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= original.agent.skills.len(),
            original.agent.skills.len() == requested.agent.skills.len(),
            skill_update_settings_match(original, requested),
            skill_update_slots_match(&original.agent, &requested.agent),
            forall|i: int| 0 <= i < index ==> skill_update_version_matches(&original.agent, &requested.agent, i),
        decreases original.agent.skills.len() - index,
    ))]
    while index < original.agent.skills.len() {
        let installed = &original.agent.skills[index];
        let desired = &requested.agent.skills[index];
        if !same_location_text(&installed.version, &desired.version) {
            let old = match &installed.version {
                Some(version) => version.as_str().to_owned(),
                None => String::new(),
            };
            let new = match &desired.version {
                Some(version) => version.as_str().to_owned(),
                None => String::new(),
            };
            let id = installed.id.as_str().to_owned();
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!skill_update_version_matches(&original.agent, &requested.agent, index as int));
                assert(old@ == retained_version_text(&original.agent.skills@[index as int].version));
                assert(new@ == retained_version_text(&requested.agent.skills@[index as int].version));
                assert(first_changed_skill_at(&original.agent, &requested.agent, index as int));
                assert(exists|i: int| #[trigger] first_changed_skill_at(&original.agent, &requested.agent, i)
                    && id@ == original.agent.skills@[i].id.0@
                    && old@ == retained_version_text(&original.agent.skills@[i].version)
                    && new@ == retained_version_text(&requested.agent.skills@[i].version));
                assert(first_retained_skill_update_rule(original, requested, Some((id, old, new))));
            }
            return Some((id, old, new));
        }
        index += 1;
    }
    None
}

/// Keep the existing ordered negotiation evidence and add the supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures appended_binding_refusal_rule(old(refused)@, final(refused)@, field@, reason@)))]
pub fn append_binding_refusal(refused: &mut Vec<BindingFieldRefusal>, field: &str, reason: String) {
    refused.push(BindingFieldRefusal {
        field: field.to_owned(),
        reason,
    });
}

/// Baseline integration services cannot replace one of the provider's model routes.
#[cfg_attr(verus_keep_ghost, verus_spec(integration => ensures baseline_integration_service_rule(service, routes, integration)))]
pub fn is_baseline_integration_service(
    service: &ServiceId,
    routes: ModelConnectionServices,
) -> bool {
    !routes.contains(service.as_str())
}
