use std::sync::Arc;

use crate::ids::{
    AgentProfileId, SandboxProfileId, ServiceId, SkillId, SubjectId, WorkspaceProfileId,
};
use crate::profiles::PublicValueTestScanner;
use crate::profiles::{
    AgentProfile, AgentProfileContent, AgentProfileRef, AgentProfileStore, AgentProvider,
    EnvironmentVariable, InMemoryProfileStore, ModelAccess, PermissionLevel, ProfileCapacityBounds,
    ProfileVisibility, SandboxProfile, SandboxProfileContent, SandboxProfileRef,
    SandboxProfileStore, SkillRef, SkillSource, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfile, WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileStore,
};

use super::*;

const CREATED: &str = "2026-09-05T00:00:00Z";
const PUBLISHED: &str = "2026-09-05T01:00:00Z";

#[derive(Clone, Copy)]
pub struct Visibilities {
    pub sandbox: ProfileVisibility,
    pub workspace: ProfileVisibility,
    pub agent: ProfileVisibility,
}

impl Default for Visibilities {
    fn default() -> Self {
        Self {
            sandbox: ProfileVisibility::Public,
            workspace: ProfileVisibility::Public,
            agent: ProfileVisibility::Public,
        }
    }
}

pub struct SeededProfiles {
    pub profiles: Arc<InMemoryProfileStore>,
    pub target: TriggerTarget,
    pub owner: SubjectId,
}

pub async fn seed_profiles(visibility: Visibilities, workspace_in_sandbox: bool) -> SeededProfiles {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let owner = SubjectId("publisher".into());
    let agent_id = AgentProfileId("agp_agent".into());
    let workspace_id = WorkspaceProfileId("wkp_workspace".into());
    let sandbox_id = SandboxProfileId("sbp_sandbox".into());

    let agent = AgentProfile {
        internal: false,
        id: agent_id.clone(),
        owner: owner.clone(),
        name: "Research Agent".into(),
        description: "Checks a proof.".into(),
        visibility: visibility.agent,
        forked_from: None,
        uses_count: 0,
        draft: AgentProfileContent {
            isolated_agent: false,
            model: Some("gpt-5".into()),
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Guarded,
            skills: vec![SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("lean"),
                version: Some("1".into()),
            }],
            system_prompt: "Check the requested proof.".into(),
        },
        draft_version: 1,
        created_at: CREATED.into(),
        updated_at: CREATED.into(),
        retired_at: None,
    };
    profiles
        .create_agent_profile(agent)
        .await
        .expect("agent profile");
    profiles
        .publish_agent_profile(&agent_id, 1, PUBLISHED.into())
        .await
        .expect("agent revision");

    let workspace = WorkspaceProfile {
        internal: false,
        id: workspace_id.clone(),
        owner: owner.clone(),
        name: "Proof Workspace".into(),
        description: "A small proof workspace.".into(),
        visibility: visibility.workspace,
        forked_from: None,
        uses_count: 0,
        draft: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "proofs".into(),
            },
            name: "proofs".into(),
            setup_commands: vec!["lake update".into()],
            agent_profiles: vec![AgentProfileRef::new(agent_id.clone(), 1)],
        },
        draft_version: 1,
        created_at: CREATED.into(),
        updated_at: CREATED.into(),
        retired_at: None,
    };
    profiles
        .create_workspace_profile(workspace)
        .await
        .expect("workspace profile");
    profiles
        .publish_workspace_profile(&workspace_id, 1, PUBLISHED.into())
        .await
        .expect("workspace revision");

    let sandbox = SandboxProfile {
        internal: false,
        availability: Default::default(),
        id: sandbox_id.clone(),
        owner: owner.clone(),
        name: "Lean Sandbox".into(),
        description: "Lean and Git.".into(),
        visibility: visibility.sandbox,
        forked_from: None,
        uses_count: 0,
        draft: SandboxProfileContent {
            runtime_image: None,
            cpu_millis: 2_000,
            memory_mib: 4_096,
            service_scopes: vec![ServiceId::new("github")],
            agent_provider: AgentProvider::default(),
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 4,
            max_agents_per_workspace: 4,
            workspace_profiles: workspace_in_sandbox
                .then(|| WorkspaceProfileRef::new(workspace_id.clone(), 1))
                .into_iter()
                .collect(),
            software_install_commands: vec!["install-lean".into()],
            environment_variables: vec![EnvironmentVariable {
                name: "LEAN_PATH".into(),
                value: "/home/cma/lean".into(),
            }],
        },
        draft_version: 1,
        created_at: CREATED.into(),
        updated_at: CREATED.into(),
        retired_at: None,
    };
    profiles
        .create_sandbox_profile(sandbox)
        .await
        .expect("sandbox profile");
    profiles
        .publish_sandbox_profile(
            &sandbox_id,
            1,
            PUBLISHED.into(),
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &PublicValueTestScanner([]),
        )
        .await
        .expect("sandbox revision");

    SeededProfiles {
        profiles,
        target: TriggerTarget {
            sandbox_profile: SandboxProfileRef::new(sandbox_id, 1),
            workspace_profile: WorkspaceProfileRef::new(workspace_id, 1),
            agent_profile: AgentProfileRef::new(agent_id, 1),
            inline: None,
        },
        owner,
    }
}

pub fn content(target: TriggerTarget) -> TriggerContent {
    TriggerContent {
        presentation: Presentation {
            title: "Check this theorem".into(),
            description: "Open a prepared Lean workspace.".into(),
            button_label: ButtonLabel::RunWithCma,
            theme: Theme::Auto,
            signup_hint: Some("Use your personal account.".into()),
        },
        target,
        reuse: ReusePolicy {
            sandbox: SandboxReusePolicy::ReuseExisting,
            workspace: WorkspaceReusePolicy::AlwaysNew,
            agent: AgentReusePolicy::Ask,
        },
        first_message: "Check theorem example.".into(),
        quick_messages: Vec::new(),
        consent: TriggerConsent {
            always_review: true,
        },
    }
}

pub fn trigger(owner: SubjectId, target: TriggerTarget) -> Trigger {
    Trigger::new(
        TriggerId::generate(),
        owner,
        content(target),
        CREATED.into(),
    )
    .expect("trigger")
}

pub fn trigger_store(seed: &SeededProfiles) -> InMemoryTriggerStore {
    let resolver: Arc<dyn TriggerProfileResolver> = seed.profiles.clone();
    InMemoryTriggerStore::new(resolver)
}
