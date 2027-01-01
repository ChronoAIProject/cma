//! Common synthetic mounted Agent fixtures used by environment and filesystem tests.
use super::*;
use crate::{resource_access::*, Authorization, Caller, Capability};
use crate::ids::{
    AgentId, AgentProfileId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId,
    WorkspaceProfileId, WorktreeId,
};
use crate::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};

pub const NOW: &str = "2026-09-05T00:00:00Z";

fn sandbox_snapshot() -> SandboxProfileSnapshot {
    SandboxProfileSnapshot {
        id: SandboxProfileId("sbp_test".into()),
        revision: 1,
        digest: "a".repeat(64),
        always_on: None,
        content: SandboxProfileContent {
            runtime_image: None,
            cpu_millis: 1_000,
            memory_mib: 2_048,
            service_scopes: vec![],
            agent_provider: AgentProvider::default(),
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 4,
            max_agents_per_workspace: 4,
            workspace_profiles: vec![],
            software_install_commands: vec![],
            environment_variables: vec![],
        },
    }
}

fn workspace_snapshot() -> WorkspaceProfileSnapshot {
    WorkspaceProfileSnapshot {
        id: WorkspaceProfileId("wkp_test".into()),
        revision: 1,
        digest: "b".repeat(64),
        content: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "project".into(),
            },
            name: "project".into(),
            setup_commands: vec![],
            agent_profiles: vec![],
        },
    }
}

fn agent_snapshot() -> AgentProfileSnapshot {
    AgentProfileSnapshot {
        id: AgentProfileId("agp_test".into()),
        revision: 1,
        digest: "c".repeat(64),
        content: AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::Medium,
            permission_level: PermissionLevel::Guarded,
            skills: vec![],
            system_prompt: String::new(),
        },
    }
}

pub fn sandbox() -> Sandbox {
    Sandbox {
        id: SandboxId("sbx_test".into()),
        owner: SubjectId("owner".into()),
        name: "research".into(),
        origin: SandboxOrigin::Manual,
        profile: sandbox_snapshot(),
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "provider-key".into(),
                provider_state_version: 1,
                issued_at: NOW.into(),
                expires_at: "2026-10-05T00:00:00Z".into(),
                grant_fingerprint: "a".repeat(64),
            }),
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

pub fn workspace() -> Workspace {
    Workspace {
        id: WorkspaceId("wks_test".into()),
        sandbox_id: SandboxId("sbx_test".into()),
        owner: SubjectId("owner".into()),
        origin: WorkspaceOrigin::Manual,
        profile: workspace_snapshot(),
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub fn worktree() -> Worktree {
    Worktree {
        id: WorktreeId("wkt_test".into()),
        workspace_id: WorkspaceId("wks_test".into()),
        sandbox_id: SandboxId("sbx_test".into()),
        owner: SubjectId("owner".into()),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "0123456789abcdef".into(),
        status: WorktreeStatus::Ready,
        agent_id: Some(AgentId("agt_test".into())),
        revision: 1,
    }
}

pub fn agent() -> Agent {
    Agent {
        id: AgentId("agt_test".into()),
        worktree_id: WorktreeId("wkt_test".into()),
        workspace_id: WorkspaceId("wks_test".into()),
        sandbox_id: SandboxId("sbx_test".into()),
        owner: SubjectId("owner".into()),
        creation_key: "create-test-agent".into(),
        creation_fingerprint: "d".repeat(64),
        profile: agent_snapshot(),
        capabilities: crate::RuntimeCapabilities::new([crate::RuntimeCapability::Conversation]),
        status: AgentStatus::Starting,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 0,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: None,
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

pub struct NoOrganizations;
#[async_trait::async_trait]
impl OrganizationAuthority for NoOrganizations {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> std::result::Result<CallerContext, MembershipError> {
        panic!("unexpected organization lookup")
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> std::result::Result<Vec<OrganizationChoice>, MembershipError> {
        Ok(vec![])
    }
}
pub fn context(subject: &str) -> CallerContext {
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            SubjectId(subject.into()),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://id.example".into(),
            subject: SubjectId(subject.into()),
            credential_id: format!("credential-{subject}"),
        },
        actor: ResourceActor::Human {
            subject: SubjectId(subject.into()),
        },
        memberships: vec![],
    }
}
pub fn persistent_home() -> SandboxHome {
    use layer3_adapter::{
        agent_sandbox::*, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope,
        RuntimeImage, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
    };
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(&SandboxId("sbx_test".into()), policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["attachment-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.into(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "sandbox-uid".into(),
            "storage-uid".into(),
        ))),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "storage-uid".into(),
    })
    .unwrap();
    home
}

#[path = "agent_attachments_test_runtime.rs"]
pub mod unavailable_runtime;
