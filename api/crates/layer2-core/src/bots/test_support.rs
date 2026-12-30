//! Shared fixtures for Bot service and worker tests.
use super::*;
use crate::{profiles::*, Authorization, Caller, Capability, SubjectId};

pub struct Profiles;
#[async_trait::async_trait]
impl BotProfileResolver for Profiles {
    async fn resolve(&self, _: &SubjectId, request: &CreateBot) -> Result<BotProfiles, BotError> {
        let reference = &request.profile;
        let agent = AgentProfileContent {
            isolated_agent: false,
            model: Some("test".into()),
            thinking_effort: ThinkingEffort::Medium,
            permission_level: PermissionLevel::Guarded,
            skills: vec![],
            system_prompt: String::new(),
        };
        let sandbox = SandboxProfileContent {
            cpu_millis: 1000,
            memory_mib: 2048,
            runtime_image: None,
            service_scopes: vec![],
            agent_provider: AgentProvider::default(),
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 1,
            max_agents_per_workspace: 1,
            workspace_profiles: vec![],
            software_install_commands: vec![],
            environment_variables: vec![],
        };
        let workspace = WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "bot-workspace".into(),
            },
            name: "bot-workspace".into(),
            setup_commands: vec![],
            agent_profiles: vec![],
        };
        Ok(BotProfiles {
            event_worker_profile: None,
            resolved_model: "test".into(),
            agent: AgentProfileRevision {
                profile_id: reference.id.clone(),
                revision: reference.revision,
                digest: content_digest(&agent).unwrap(),
                content: agent,
                published_at: crate::now_rfc3339(),
            },
            sandbox: SandboxProfileRevision {
                profile_id: crate::SandboxProfileId("sbp_test".into()),
                revision: 1,
                digest: content_digest(&sandbox).unwrap(),
                content: sandbox,
                published_at: crate::now_rfc3339(),
            },
            workspace: WorkspaceProfileRevision {
                profile_id: crate::WorkspaceProfileId("wkp_test".into()),
                revision: 1,
                digest: content_digest(&workspace).unwrap(),
                content: workspace,
                published_at: crate::now_rfc3339(),
            },
        })
    }
}
pub fn caller(subject: &str) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new([Capability::ManageOwnBots]),
    )
}

pub async fn request_operation(
    service: &BotService,
    caller: &Caller,
    id: &str,
    operation: BotOperation,
) -> Result<Bot, BotError> {
    service.admit(caller, id, operation).await
}

pub fn input() -> CreateBot {
    CreateBot {
        event_worker_profile: None,
        name: "test bot".into(),
        external_bot_id: uuid::Uuid::new_v4().to_string(),
        connection_ref: None,
        image: None,
        repository: None,
        inline_agent: None,
        profile: AgentProfileRef::new(crate::AgentProfileId("agp_test".into()), 1),
        sandbox_profile: None,
        workspace_profile: None,
        admission: BotAdmission::Scoped {
            senders: IdentityAdmission::Open,
            chats: IdentityAdmission::Open,
            groups: GroupAdmission::Deny,
        },
        reply: BotReply {
            auto_final: true,
            ack_after_ms: 2000,
        },
    }
}
