use std::collections::BTreeSet;

use cma_sandbox_contract::agent_provider::SERVICE_CREDENTIAL_ENVIRONMENT_NAMES;
use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_types::{SandboxProfileId, ServiceId};
use serde::{Deserialize, Serialize};

use super::common::{ProfileError, WorkspaceProfileRef};
use super::rules::valid_runtime_image;
use super::validation::validate_commands;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ModelAccess {
    ChronoaiManaged,
    OwnCredentials,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileCapacityBounds {
    pub min_cpu_millis: u32,
    pub max_cpu_millis: u32,
    pub min_memory_mib: u32,
    pub max_memory_mib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct EnvironmentVariable {
    pub name: String,
    pub value: String,
}

impl EnvironmentVariable {
    // formal: core — Pass the exact variable and reserved names to the checked decision. | profiles::sandbox::profile_environment_refusal
    fn validate(&self, provider: AgentProvider) -> Result<(), ProfileError> {
        match profile_environment_refusal(
            &self.name,
            &self.value,
            SERVICE_CREDENTIAL_ENVIRONMENT_NAMES,
            provider.reserved_environment_names(),
        ) {
            Some(EnvironmentRefusal::ReservedName) => Err(ProfileError::new(
                "reserved_environment_variable",
                "environment_variables.name",
            )),
            Some(EnvironmentRefusal::NullValue) => Err(ProfileError::new(
                "invalid_environment_value",
                "environment_variables.value",
            )),
            None => Ok(()),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxProfileContent {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    /// Immutable OCI image selected by Agent Manager.  A missing value uses
    /// the deployment's system default image.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub runtime_image: Option<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default, rename = "nyxid_services"))]
    pub service_scopes: Vec<ServiceId>,
    pub agent_provider: AgentProvider,
    pub model_access: ModelAccess,
    pub max_workspaces: u8,
    pub max_agents_per_workspace: u8,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub workspace_profiles: Vec<WorkspaceProfileRef>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub software_install_commands: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub environment_variables: Vec<EnvironmentVariable>,
}

impl PartialEq for SandboxProfileContent {
    // formal: core — Compare the exact stored configurations through same_sandbox_profile.
    fn eq(&self, other: &Self) -> bool {
        same_sandbox_profile(self, other)
    }
}

/// Compare the complete immutable Sandbox configuration.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures sandbox_profile_equality_rule(left, right, equal)))]
pub fn same_sandbox_profile(left: &SandboxProfileContent, right: &SandboxProfileContent) -> bool {
    if left.cpu_millis != right.cpu_millis
        || left.memory_mib != right.memory_mib
        || left.max_workspaces != right.max_workspaces
        || left.max_agents_per_workspace != right.max_agents_per_workspace
        || left.agent_provider as u8 != right.agent_provider as u8
        || left.model_access as u8 != right.model_access as u8
        || !super::workspace::same_location_text(&left.runtime_image, &right.runtime_image)
        || left.service_scopes.len() != right.service_scopes.len()
        || left.workspace_profiles.len() != right.workspace_profiles.len()
        || left.software_install_commands.len() != right.software_install_commands.len()
        || left.environment_variables.len() != right.environment_variables.len()
    {
        return false;
    }

    let mut service = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant service <= left.service_scopes.len(),
            sandbox_profile_header_matches(left, right),
            forall|i: int| 0 <= i < service
                ==> #[trigger] left.service_scopes@[i].0@ == right.service_scopes@[i].0@,
        decreases left.service_scopes.len() - service,
    ))]
    while service < left.service_scopes.len() {
        if left.service_scopes[service].as_str() != right.service_scopes[service].as_str() {
            return false;
        }
        service += 1;
    }

    let mut reference = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant reference <= left.workspace_profiles.len(),
            sandbox_profile_header_matches(left, right),
            sandbox_service_scopes_match(left, right),
            forall|i: int| 0 <= i < reference
                ==> #[trigger] workspace_profile_reference(&left.workspace_profiles@[i])
                    == workspace_profile_reference(&right.workspace_profiles@[i]),
        decreases left.workspace_profiles.len() - reference,
    ))]
    while reference < left.workspace_profiles.len() {
        let prior = &left.workspace_profiles[reference];
        let next = &right.workspace_profiles[reference];
        if prior.revision != next.revision || prior.id.as_str() != next.id.as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(workspace_profile_reference(&left.workspace_profiles@[reference as int])
                    != workspace_profile_reference(&right.workspace_profiles@[reference as int]));
            }
            return false;
        }
        reference += 1;
    }

    let mut command = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant command <= left.software_install_commands.len(),
            sandbox_profile_header_matches(left, right),
            sandbox_service_scopes_match(left, right),
            sandbox_workspace_references_match(left, right),
            forall|i: int| 0 <= i < command
                ==> #[trigger] left.software_install_commands@[i]@ == right.software_install_commands@[i]@,
        decreases left.software_install_commands.len() - command,
    ))]
    while command < left.software_install_commands.len() {
        if left.software_install_commands[command].as_str()
            != right.software_install_commands[command].as_str()
        {
            return false;
        }
        command += 1;
    }

    let mut variable = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant variable <= left.environment_variables.len(),
            sandbox_profile_header_matches(left, right),
            sandbox_service_scopes_match(left, right),
            sandbox_workspace_references_match(left, right),
            sandbox_install_commands_match(left, right),
            forall|i: int| 0 <= i < variable
                ==> #[trigger] environment_variable_identity(&left.environment_variables@[i])
                    == environment_variable_identity(&right.environment_variables@[i]),
        decreases left.environment_variables.len() - variable,
    ))]
    while variable < left.environment_variables.len() {
        let prior = &left.environment_variables[variable];
        let next = &right.environment_variables[variable];
        if prior.name.as_str() != next.name.as_str() || prior.value.as_str() != next.value.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(environment_variable_identity(&left.environment_variables@[variable as int])
                    != environment_variable_identity(&right.environment_variables@[variable as int]));
            }
            return false;
        }
        variable += 1;
    }
    true
}

impl SandboxProfileContent {
    /// The exact service scopes configured in this revision.
    pub fn service_scopes(&self) -> &[ServiceId] {
        &self.service_scopes
    }

    pub fn validate(&self, bounds: ProfileCapacityBounds) -> Result<(), ProfileError> {
        use super::rules::{
            sandbox_capacity_refusal, SandboxBounds, SandboxCapacity, SandboxCapacityRefusal,
        };
        let bounds = SandboxBounds {
            min_cpu_millis: bounds.min_cpu_millis,
            max_cpu_millis: bounds.max_cpu_millis,
            min_memory_mib: bounds.min_memory_mib,
            max_memory_mib: bounds.max_memory_mib,
        };
        let capacity = SandboxCapacity {
            cpu_millis: self.cpu_millis,
            memory_mib: self.memory_mib,
            image_valid: self
                .runtime_image
                .as_deref()
                .is_none_or(valid_runtime_image),
            max_workspaces: self.max_workspaces,
            max_agents: self.max_agents_per_workspace,
            workspace_profiles: self.workspace_profiles.len(),
            has_unpublished_reference: self
                .workspace_profiles
                .iter()
                .any(|reference| reference.revision == 0),
        };
        if let Some(refusal) = sandbox_capacity_refusal(bounds, capacity) {
            let (code, field) = match refusal {
                SandboxCapacityRefusal::Cpu => ("cpu_out_of_bounds", "cpu_millis"),
                SandboxCapacityRefusal::Memory => ("memory_out_of_bounds", "memory_mib"),
                SandboxCapacityRefusal::RuntimeImage => ("invalid_runtime_image", "runtime_image"),
                SandboxCapacityRefusal::WorkspaceLimit => {
                    ("invalid_workspace_limit", "max_workspaces")
                }
                SandboxCapacityRefusal::AgentLimit => {
                    ("invalid_agent_limit", "max_agents_per_workspace")
                }
                SandboxCapacityRefusal::WorkspaceReference => {
                    ("invalid_workspace_profile_reference", "workspace_profiles")
                }
            };
            return Err(ProfileError::new(code, field));
        }
        validate_commands(&self.software_install_commands, 32)?;
        if self.environment_variables.len() > 64 {
            return Err(ProfileError::new(
                "too_many_environment_variables",
                "environment_variables",
            ));
        }
        self.environment_variables
            .iter()
            .try_for_each(|variable| variable.validate(self.agent_provider))?;
        let names: BTreeSet<_> = self
            .environment_variables
            .iter()
            .map(|variable| variable.name.as_str())
            .collect();
        if names.len() != self.environment_variables.len() {
            return Err(ProfileError::new(
                "duplicate_environment_variable",
                "environment_variables",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxProfileRevision {
    pub profile_id: SandboxProfileId,
    pub revision: u32,
    pub content: SandboxProfileContent,
    pub digest: String,
    pub published_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxProfileSnapshot {
    pub id: SandboxProfileId,
    pub revision: u32,
    pub digest: String,
    /// Per-Sandbox automatic-pause exception requiring administrator approval.
    /// Owners may relinquish it. `None` preserves historical profile
    /// availability until the platform auto-pause policy is enabled.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub always_on: Option<bool>,
    pub content: SandboxProfileContent,
}

impl From<&SandboxProfileRevision> for SandboxProfileSnapshot {
    fn from(revision: &SandboxProfileRevision) -> Self {
        Self {
            id: revision.profile_id.clone(),
            revision: revision.revision,
            digest: revision.digest.clone(),
            always_on: None,
            content: revision.content.clone(),
        }
    }
}

impl PartialEq for SandboxProfileSnapshot {
    // formal: core — Compare the exact retained snapshot. | profiles::sandbox::same_sandbox_profile_snapshot
    fn eq(&self, other: &Self) -> bool {
        same_sandbox_profile_snapshot(self, other)
    }
}

/// Compare the full pinned Sandbox configuration and its retained availability setting.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures sandbox_profile_snapshot_equality_rule(left, right, equal)))]
pub fn same_sandbox_profile_snapshot(
    left: &SandboxProfileSnapshot,
    right: &SandboxProfileSnapshot,
) -> bool {
    left.id.as_str() == right.id.as_str()
        && left.revision == right.revision
        && left.digest.as_str() == right.digest.as_str()
        && left.always_on == right.always_on
        && same_sandbox_profile(&left.content, &right.content)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EnvironmentRefusal {
    ReservedName,
    NullValue,
}

/// Classify a profile variable before duplicate-name handling in the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_environment_rule(name@, value@, service_names@, provider_names@, result)
))]
pub fn profile_environment_refusal(
    name: &str,
    value: &str,
    service_names: &[&str],
    provider_names: &[&str],
) -> Option<EnvironmentRefusal> {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return Some(EnvironmentRefusal::ReservedName);
    }
    if !matches!(bytes[0], b'A'..=b'Z' | b'_') {
        return Some(EnvironmentRefusal::ReservedName);
    }
    if !bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == environment_name_byte(*byte)))]
        |byte| matches!(*byte, b'A'..=b'Z' | b'0'..=b'9' | b'_'),
    ) {
        return Some(EnvironmentRefusal::ReservedName);
    }
    if name == "PATH"
        || name == "HOME"
        || service_names.contains(&name)
        || provider_names.contains(&name)
        || environment_namespace_reserved(bytes)
    {
        return Some(EnvironmentRefusal::ReservedName);
    }
    if value.chars().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == (scalar != '\0')))]
        |scalar| scalar != '\0',
    ) {
        None
    } else {
        Some(EnvironmentRefusal::NullValue)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(reserved => ensures environment_namespace_rule(name@, reserved)))]
pub fn environment_namespace_reserved(name: &[u8]) -> bool {
    let prefix = [b'C', b'H', b'R', b'O', b'N', b'O', b'_'];
    if name.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), prefix.len() <= name.len(),
            prefix@ == environment_namespace(),
            forall|i: int| 0 <= i < index ==> #[trigger] name@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if name[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}
