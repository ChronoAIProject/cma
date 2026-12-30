use layer2_core::{
    ids::{SandboxId, SandboxProfileId, SubjectId},
    profiles::{
        AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
    },
    sandbox::{
        Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState,
        SandboxStatus, SandboxWorkState,
    },
};

const NOW: &str = "2026-01-01T00:00:00Z";

fn sandbox(id: &str) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId("owner".into()),
        name: "research".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_test".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Retired,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: true,
            current: None,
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
        retired_at: Some(NOW.into()),
        purge_after: None,
        revision: 1,
    }
}

#[test]
fn binding_recovery_keeps_the_first_sandbox_authority() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        sandbox::{RuntimeBinding, SandboxCredentialAuthority},
        CoreError,
    };

    let original = sandbox("sbx_recovery");
    let mut retained = RecoveryParents::default();
    retained.observe_sandbox(&original).unwrap();

    let mut later_revision = original.clone();
    later_revision.revision = 8;
    retained.observe_sandbox(&later_revision).unwrap();

    let mut changed: [Sandbox; 3] = std::array::from_fn(|_| later_revision.clone());
    changed[0].lifecycle.runtime_generation_high_water = 1;
    changed[1].runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: None,
        bound_at: NOW.into(),
    });
    changed[2].credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: NOW.into(),
        grant_fingerprint: "fingerprint".into(),
    });
    for candidate in &changed {
        for _ in 0..2 {
            assert!(matches!(
                retained.observe_sandbox(candidate),
                Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
            ));
        }
        retained.observe_sandbox(&original).unwrap();
    }
}

#[test]
fn binding_recovery_fences_every_present_sandbox_authority_field() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        sandbox::{RuntimeBinding, SandboxCredentialAuthority},
        CoreError,
    };

    let mut original = sandbox("sbx_recovery");
    original.runtime = Some(RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: Some(7),
        bound_at: NOW.into(),
    });
    original.credential.current = Some(SandboxCredentialAuthority {
        generation: 3,
        provider_key_id: "retained".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: "2026-01-02T00:00:00Z".into(),
        grant_fingerprint: "grant".into(),
    });

    type RuntimeChange = fn(&mut RuntimeBinding);
    let runtime_changes: [(&str, RuntimeChange); 5] = [
        ("boot ID", |runtime| runtime.boot_id = None),
        ("runtime ID", |runtime| runtime.runtime_id = "other".into()),
        ("runtime version", |runtime| {
            runtime.runtime_version = "2".into()
        }),
        ("provision generation", |runtime| {
            runtime.provision_generation = Some(8)
        }),
        ("bound time", |runtime| {
            runtime.bound_at = "2026-01-01T01:00:00Z".into()
        }),
    ];
    type CredentialChange = fn(&mut SandboxCredentialAuthority);
    let credential_changes: [(&str, CredentialChange); 6] = [
        ("generation", |credential| credential.generation = 4),
        ("key ID", |credential| {
            credential.provider_key_id = "other".into()
        }),
        ("state version", |credential| {
            credential.provider_state_version = 2
        }),
        ("issued time", |credential| {
            credential.issued_at = "2026-01-01T01:00:00Z".into()
        }),
        ("expiry time", |credential| {
            credential.expires_at = "2026-01-03T00:00:00Z".into()
        }),
        ("grant fingerprint", |credential| {
            credential.grant_fingerprint = "other".into()
        }),
    ];
    let runtime_candidates = runtime_changes.map(|(field, change)| {
        let mut candidate = original.clone();
        change(candidate.runtime.as_mut().unwrap());
        (field, candidate)
    });
    let credential_candidates = credential_changes.map(|(field, change)| {
        let mut candidate = original.clone();
        change(candidate.credential.current.as_mut().unwrap());
        (field, candidate)
    });

    let mut retained = RecoveryParents::default();
    retained.observe_sandbox(&original).unwrap();
    for (field, candidate) in runtime_candidates.into_iter().chain(credential_candidates) {
        assert!(
            matches!(
                retained.observe_sandbox(&candidate),
                Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
            ),
            "changed {field} must be refused"
        );
        retained.observe_sandbox(&original).unwrap();
    }
}

#[test]
fn binding_recovery_keeps_the_first_workspace_authority() {
    use cma_gateway::binding_store::RecoveryParents;
    use layer2_core::{
        ids::{AgentProfileId, WorkspaceId, WorkspaceProfileId},
        profiles::{
            AgentProfileRef, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
        },
        sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
        },
        CoreError,
    };

    let original = Workspace {
        id: WorkspaceId("wks_recovery".into()),
        sandbox_id: SandboxId("sbx_recovery".into()),
        owner: SubjectId("owner".into()),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_recovery".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec!["true".into(), "false".into()],
                agent_profiles: vec![
                    AgentProfileRef::new(AgentProfileId("agp_first".into()), 1),
                    AgentProfileRef::new(AgentProfileId("agp_second".into()), 1),
                ],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    };

    let mut retained = RecoveryParents::default();
    retained.observe_workspace(&original).unwrap();

    let mut later_revision = original.clone();
    later_revision.revision = 8;
    retained.observe_workspace(&later_revision).unwrap();

    let mut changed: [Workspace; 14] = std::array::from_fn(|_| later_revision.clone());
    changed[0].origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    changed[1].profile.revision = 2;
    changed[2].path = "/home/cma/other".into();
    changed[3].source = WorkspaceSource::GitRepository {
        url: "https://example.com/repo".into(),
        reference: None,
    };
    changed[4].resolved_commit = Some("c".repeat(40));
    changed[5].profile.id = WorkspaceProfileId("wkp_other".into());
    changed[6].profile.digest = "d".repeat(64);
    changed[7].profile.content.name = "renamed".into();
    changed[8].profile.content.location = WorkspaceLocation::Directory {
        name: "another-directory".into(),
    };
    changed[9]
        .profile
        .content
        .setup_commands
        .push("true".into());
    changed[10]
        .profile
        .content
        .agent_profiles
        .push(AgentProfileRef::new(
            AgentProfileId("agp_fixture".into()),
            1,
        ));
    changed[11].profile.content.setup_commands.swap(0, 1);
    changed[12].profile.content.agent_profiles.swap(0, 1);
    changed[13].profile.content.agent_profiles[0].revision = 2;
    for candidate in &changed {
        assert!(matches!(
            retained.observe_workspace(candidate),
            Err(CoreError::InvalidState(reason)) if reason == "binding recovery authority changed or is busy"
        ));
        retained.observe_workspace(&original).unwrap();
    }
}
