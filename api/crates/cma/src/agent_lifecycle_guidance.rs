//! Layer 1 and deployment configuration projections for versioned Agent guidance.
pub(crate) use cma_sandbox_ops::lifecycle_guidance::{
    admission_instructions, is_prepared_prompt, managed_v2, managed_v3, prepared_revision,
    ManagedInstructionPolicy, GITHUB_API_V1,
};
#[cfg(test)]
pub(crate) use cma_sandbox_ops::lifecycle_guidance::{
    compose_managed, managed_guidance, managed_v4, managed_v5, managed_v6, managed_v7, managed_v8,
    managed_v9, split_managed, BROWSER_RECOVERY_V1, CATALOG_SERVICE_RECOVERY_V1, CLARIFICATION_V1,
    DOCUMENTS_V1, FIRST_PERMISSION_REPORT_V1, GITHUB_PERMISSION_V1, MANUAL_SERVICE_RECOVERY_V1,
    MEMORY_V1, PERMISSION_REMEDIATION_V1, PUBLIC_GITHUB_SOURCE_V1, SESSION_GUIDANCE_V1,
};
use cma_sandbox_ops::lifecycle_guidance_admission::{self as admission, InstructionUpdate};
use layer1_public::rest::{AgentLifecycleCreateRequest, AgentLifecycleProfile};

/// Mixed-version deployments require every replica to read prepared plans.
// formal: core — Bind deployment feature flags to the shared prepared admission. | cma_sandbox_ops::lifecycle_guidance_admission::prepared_admission_instructions
pub(crate) fn prepared_admission_instructions(flags: &crate::config::FeatureFlags) -> &'static str {
    admission::prepared_admission_instructions(
        flags.native_prepared_guidance_alignment_enabled,
        flags.public_github_reads_v1,
        || configured_admission_instructions(flags),
    )
}

// formal: core — Forward original deployment flags to the versioned guidance table. | cma_sandbox_ops::lifecycle_guidance::configured_guidance
pub(crate) fn configured_admission_instructions(
    flags: &crate::config::FeatureFlags,
) -> &'static str {
    cma_sandbox_ops::lifecycle_guidance::configured_guidance(
        flags.session_guidance_v4,
        flags.session_guidance_v5,
        flags.session_guidance_v6,
        flags.session_guidance_v7,
        flags.session_guidance_v8,
        flags.computer_recovery_enabled,
        flags.public_github_reads_v1,
    )
}

// formal: core — Supply the current profile prompt and install only the shared optional update. | cma_sandbox_ops::lifecycle_guidance_admission::profile_prompt_update
pub(crate) fn profile_with_instructions(
    mut profile: AgentLifecycleProfile,
    instructions: Option<&str>,
) -> AgentLifecycleProfile {
    if let Some(prompt) =
        admission::profile_prompt_update(instructions, profile.system_prompt.as_deref())
    {
        profile.system_prompt = Some(prompt);
    }
    profile
}

// formal: core — Apply the original profile routing to the cloned public request. | cma_sandbox_ops::lifecycle_guidance_admission::instruction_update
pub(super) fn provisioning_request(
    request: &AgentLifecycleCreateRequest,
    instructions: Option<&str>,
) -> AgentLifecycleCreateRequest {
    let mut request = request.clone();
    request.profile = match admission::instruction_update(instructions, request.profile.take()) {
        InstructionUpdate::Keep(profile) => profile,
        InstructionUpdate::Existing(instructions, profile) => {
            Some(profile_with_instructions(profile, Some(instructions)))
        }
        InstructionUpdate::New(instructions) => Some(profile_with_instructions(
            AgentLifecycleProfile::default(),
            Some(instructions),
        )),
    };
    request
}

#[cfg(test)]
#[path = "agent_lifecycle_guidance_tests.rs"]
mod tests;
