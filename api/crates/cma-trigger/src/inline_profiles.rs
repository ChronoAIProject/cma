//! Private profile creation for a resolved inline Trigger target.

use layer2_core::profiles::{
    AgentProfileContent, AgentProfileRef, AgentProvider, ModelAccess,
    PrivateProfileCreationService, SandboxProfileContent, SandboxProfileRef, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileRef,
};
use layer2_core::trigger_domain::{TriggerInlineTarget, TriggerReferenceError, TriggerTarget};
use layer2_core::SubjectId;

use crate::inline_profile_rules::{inline_workspace_location, InlineWorkspaceLocation};

/// Create or reuse the private revisions for a validated, resolved Trigger target.
/// The caller supplies the content key computed with its resolved capacity.
// formal: blocked — PrivateProfileCreationService async writes and Serde profile values.
// Repository selection uses inline_workspace_location. Profile IDs pass directly
// to their consuming write, whose order is covered at the public boundary.
pub async fn create_inline_trigger_profiles(
    profiles: &PrivateProfileCreationService,
    owner: &SubjectId,
    inline: TriggerInlineTarget,
    key_digest: &str,
    cpu_millis: u32,
    memory_mib: u32,
) -> Result<TriggerTarget, TriggerReferenceError> {
    let key = format!("trigger-inline:{key_digest}");
    let agent = profiles
        .create_agent_for_owner(
            owner,
            &format!("{key}:agent"),
            "Inline Trigger Agent".into(),
            "Internal Agent Manager Trigger configuration".into(),
            AgentProfileContent {
                isolated_agent: false,
                model: inline.agent.model.clone(),
                thinking_effort: inline.agent.reasoning_effort,
                permission_level: inline.agent.permission_mode,
                skills: inline.agent.skills.clone(),
                system_prompt: inline.agent.system_prompt.clone(),
            },
        )
        .await
        .map_err(|_| TriggerReferenceError::Unavailable {
            field: "target.inline.agent",
        })?;
    let agent_ref = AgentProfileRef::new(agent.profile_id.clone(), agent.revision);

    let repository = inline
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.repository.as_ref())
        .map(|repository| (repository.url.as_str(), repository.reference.as_deref()));
    let location = match inline_workspace_location(repository) {
        InlineWorkspaceLocation::Repository(url, reference) => WorkspaceLocation::GitRepository {
            url: url.to_owned(),
            reference: reference.map(str::to_owned),
        },
        InlineWorkspaceLocation::Directory => WorkspaceLocation::Directory {
            name: "workspace".into(),
        },
    };
    let workspace = profiles
        .create_workspace_for_owner(
            owner,
            &format!("{key}:workspace"),
            "Inline Trigger Workspace".into(),
            "Internal Agent Manager Trigger workspace configuration".into(),
            WorkspaceProfileContent {
                location,
                name: "workspace".into(),
                setup_commands: Vec::new(),
                agent_profiles: vec![agent_ref],
            },
        )
        .await
        .map_err(|_| TriggerReferenceError::Unavailable {
            field: "target.inline.workspace",
        })?;
    let workspace_ref = WorkspaceProfileRef::new(workspace.profile_id.clone(), workspace.revision);
    let sandbox = profiles
        .create_sandbox_for_owner(
            owner,
            &format!("{key}:sandbox"),
            "Inline Trigger Sandbox".into(),
            "Internal Agent Manager Trigger sandbox configuration".into(),
            SandboxProfileContent {
                cpu_millis,
                memory_mib,
                runtime_image: inline
                    .image
                    .as_ref()
                    .and_then(|image| image.reference.clone()),
                service_scopes: inline.agent.services.clone(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 16,
                max_agents_per_workspace: 16,
                workspace_profiles: vec![workspace_ref.clone()],
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        )
        .await
        .map_err(|_| TriggerReferenceError::Unavailable {
            field: "target.inline.image",
        })?;
    Ok(TriggerTarget {
        sandbox_profile: SandboxProfileRef::new(sandbox.profile_id, sandbox.revision),
        workspace_profile: workspace_ref,
        agent_profile: AgentProfileRef::new(agent.profile_id, agent.revision),
        inline: Some(inline),
    })
}
