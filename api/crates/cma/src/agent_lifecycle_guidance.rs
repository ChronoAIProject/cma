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
use cma_sandbox_ops::lifecycle_guidance_rules::guidance_prepared_aligned;
use layer1_public::rest::{AgentLifecycleCreateRequest, AgentLifecycleProfile};

/// Mixed-version deployments require every replica to read prepared plans.
pub(crate) fn prepared_admission_instructions(flags: &crate::config::FeatureFlags) -> &'static str {
    if guidance_prepared_aligned(
        flags.native_prepared_guidance_alignment_enabled,
        flags.public_github_reads_v1,
    ) {
        configured_admission_instructions(flags)
    } else {
        managed_v3()
    }
}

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

pub(crate) fn profile_with_instructions(
    mut profile: AgentLifecycleProfile,
    instructions: Option<&str>,
) -> AgentLifecycleProfile {
    if let Some(instructions) = instructions {
        profile.system_prompt = Some(cma_sandbox_ops::lifecycle_guidance::compose_managed(
            Some(instructions),
            profile.system_prompt.as_deref().unwrap_or_default(),
        ));
    }
    profile
}

pub(super) fn provisioning_request(
    request: &AgentLifecycleCreateRequest,
    instructions: Option<&str>,
) -> AgentLifecycleCreateRequest {
    let mut request = request.clone();
    if instructions.is_some() {
        request.profile = Some(profile_with_instructions(
            request.profile.unwrap_or_default(),
            instructions,
        ));
    }
    request
}

#[cfg(test)]
#[path = "agent_lifecycle_guidance_tests.rs"]
mod tests;
