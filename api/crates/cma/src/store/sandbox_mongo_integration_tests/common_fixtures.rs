pub(in crate::store) use super::conversation_fixtures::ready_conversation_fixture;
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

pub(super) fn operation_lease(id: &str, kind: MajorOpKind, at: &str) -> ActiveOpLease {
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(at)
        .unwrap()
        .timestamp_millis();
    ActiveOpLease::successor(
        None,
        format!("fixture-{id}"),
        kind,
        "worker".into(),
        admitted_at,
    )
    .unwrap()
}

pub(super) async fn database(prefix: &str) -> (Client, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
    let client = Client::with_uri_str(uri)
        .await
        .expect("test Mongo connects");
    let sequence = DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("cma_804_{prefix}_{}_{sequence}", std::process::id());
    (client, name)
}

pub(super) fn command_uses_snapshot_read(command: &Document) -> bool {
    command
        .get_document("readConcern")
        .ok()
        .and_then(|concern| concern.get_str("level").ok())
        == Some("snapshot")
}

pub(in crate::store) async fn seed_pending_ordinary_sandbox_work(
    store: &MongoSandboxStore,
    id: &SandboxId,
) {
    // Historical rows can carry an ordinary queue entry before any worker claims it.
    let queued = store
        .sandboxes
        .update_one(
            doc! {"_id": id.as_str(), "work_pending": false, "work_lease_expires_at": null},
            doc! {"$set": {"work_pending": true}},
        )
        .await
        .unwrap();
    assert_eq!(queued.modified_count, 1);
}

pub(in crate::store) fn sandbox(id: &str) -> Sandbox {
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

pub(in crate::store) async fn seed_title_parent(store: &MongoSandboxStore, agent: &Agent) {
    let generation = agent.conversation.runtime_generation.unwrap();
    let mut parent = sandbox(agent.sandbox_id.as_str());
    parent.owner = agent.owner.clone();
    parent.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-title-fixture".into(),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(generation),
        bound_at: agent.created_at.clone(),
    });
    parent.lifecycle.runtime_generation_high_water = generation;
    store.create_sandbox(parent).await.unwrap();
}

pub(super) fn provisioning_sandbox(id: &str) -> Sandbox {
    let mut sandbox = sandbox(id);
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.credential.key_generation = 0;
    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    sandbox.hydrate_operation_lease(Some(operation_lease(
        id,
        MajorOpKind::ProvisionSandbox,
        NOW,
    )));
    sandbox
}

pub(super) fn admission(id: &str, limit: u16) -> SandboxAdmission {
    SandboxAdmission::new(
        provisioning_sandbox(id),
        SandboxAdmissionName::Allocate("research".into()),
        limit,
        NOW.into(),
    )
    .unwrap()
}

pub(super) fn retired_sandbox(id: &str) -> Sandbox {
    let mut sandbox = sandbox(id);
    sandbox.status = SandboxStatus::Retired;
    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    sandbox.work = SandboxWorkState::settled(NOW.into());
    sandbox.retired_at = Some(NOW.into());
    sandbox.purge_after = Some(NOW.into());
    sandbox
}

pub(super) fn credential(sandbox_id: &str, plaintext: &str) -> CredentialMaterial {
    CredentialMaterial {
        source: Default::default(),
        github_route: None,
        sandbox_id: SandboxId(sandbox_id.into()),
        owner: SubjectId("owner".into()),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "provider-key".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: "2026-10-05T00:00:00Z".into(),
            grant_fingerprint: "c".repeat(64),
        },
        value: SecretValue::new(plaintext.into()),
    }
}

pub(in crate::store) fn encryption_key() -> AuthEncryptionKey {
    AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
        .expect("test encryption key")
}

pub(super) fn agent_profile(id: &str) -> AgentProfile {
    AgentProfile {
        internal: false,
        id: AgentProfileId(id.into()),
        owner: SubjectId("owner".into()),
        name: "Research agent".into(),
        description: String::new(),
        visibility: ProfileVisibility::Private,
        forked_from: None,
        uses_count: 0,
        draft: AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::Medium,
            permission_level: PermissionLevel::Guarded,
            skills: vec![],
            system_prompt: String::new(),
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    }
}

pub(super) fn workspace_service_profile(id: &str, name: &str) -> WorkspaceProfile {
    WorkspaceProfile {
        internal: false,
        id: WorkspaceProfileId(id.into()),
        owner: SubjectId("owner".into()),
        name: format!("{name} profile"),
        description: "Workspace admission integration profile".into(),
        visibility: ProfileVisibility::Private,
        forked_from: None,
        uses_count: 0,
        draft: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory { name: name.into() },
            name: name.into(),
            setup_commands: vec![],
            agent_profiles: vec![],
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    }
}

pub(super) fn worktree_and_agent(sandbox_id: &SandboxId) -> (Worktree, Agent) {
    let agent_id = AgentId("agt_atomic".into());
    let worktree = Worktree {
        id: WorktreeId("wkt_atomic".into()),
        workspace_id: WorkspaceId("wks_atomic".into()),
        sandbox_id: sandbox_id.clone(),
        owner: SubjectId("owner".into()),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "0123456789abcdef".into(),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent_id.clone()),
        revision: 1,
    };
    let agent = Agent {
        id: agent_id,
        worktree_id: worktree.id.clone(),
        workspace_id: worktree.workspace_id.clone(),
        sandbox_id: sandbox_id.clone(),
        owner: worktree.owner.clone(),
        creation_key: "create-atomic".into(),
        creation_fingerprint: "d".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_test".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: agent_profile("agp_test").draft,
        },
        capabilities: layer2_core::RuntimeCapabilities::new([
            layer2_core::RuntimeCapability::Conversation,
        ]),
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
    };
    (worktree, agent)
}

pub(super) fn workspace(sandbox: &Sandbox, id: &str, name: &str) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_mongo".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: name.into() },
                name: name.into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: name.into(),
        path: format!("/home/cma/{name}"),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(super) fn workspace_admission(workspace: Workspace) -> WorkspaceAdmission {
    WorkspaceAdmission {
        binding: None,
        workspace,
        kind: WorkspaceAdmissionKind::Manual,
        event_at: NOW.into(),
    }
}

pub(in crate::store) async fn publish_fixture_workspace_ready(
    store: &crate::store::MongoSandboxStore,
    parent: &layer2_core::sandbox::Sandbox,
    id: &layer2_core::WorkspaceId,
) -> layer2_core::sandbox::Workspace {
    use layer2_core::sandbox::store::{
        ClaimedWork, SandboxStore, WorkAuthority, WorkspaceStore, WorkspaceWorkerStore,
        WORK_LEASE_SECONDS,
    };
    use std::time::{Duration, SystemTime};

    let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(current.owner, parent.owner);
    let parent = &current;
    let begun = tokio::time::Instant::now();
    let clock = SystemTime::now();
    let now = layer2_core::rfc3339_at(clock);
    let expires = layer2_core::rfc3339_at(clock + Duration::from_secs(WORK_LEASE_SECONDS));
    let claimed = store
        .claim_workspace_work(id, "fixture-workspace-worker", now.clone(), expires.clone())
        .await
        .unwrap()
        .unwrap();
    let authority = WorkAuthority::new(ClaimedWork::Workspace(Box::new(claimed.clone())), begun)
        .with_parent(parent.clone())
        .unwrap();
    let published = store
        .scope_workspace_publication(Box::pin(authority.run(
            async {
                let (lease, _) = store.workspace_operation(&claimed).await?;
                store
                    .pin_workspace_effect_target(&claimed, &lease, parent, &[])
                    .await?;
                let mut initialized = claimed.clone();
                initialized.record_resolved_commit("a".repeat(40)).unwrap();
                let ready = store
                    .publish_workspace_initialization(&claimed, parent, &lease, initialized, &now)
                    .await?;
                Ok(ready.status == layer2_core::sandbox::WorkspaceStatus::Ready)
            },
            || store.renew_workspace_authority(&claimed, &now, &expires),
        )))
        .await
        .unwrap();
    assert!(published);
    store.get_workspace(id).await.unwrap().unwrap()
}

pub(in crate::store) fn ready_workspace(parent: &Sandbox, id: &str, name: &str) -> Workspace {
    let mut workspace = workspace(parent, id, name);
    workspace.resolved_commit = Some("a".repeat(40));
    workspace.status = WorkspaceStatus::Ready;
    workspace.work = WorkspaceWorkState::new(NOW.into());
    workspace.ready_at = Some(NOW.into());
    workspace
}

pub(super) fn agent_admission(workspace: &Workspace, key: &str, id: &str) -> AgentAdmission {
    AgentAdmission {
        binding: None,
        created_by: None,
        owner: workspace.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: AgentId(format!("agt_{id}")),
        worktree_id: WorktreeId(format!("wkt_{id}")),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_agent_admission".into()),
            revision: 3,
            digest: "c".repeat(64),
            content: agent_profile("agp_agent_admission").draft,
        },
        capabilities: layer2_core::RuntimeCapabilities::new([
            layer2_core::RuntimeCapability::Conversation,
        ]),
        title: None,
        first_message: None,
        origin: AgentOrigin::Manual,
        creation_key: key.into(),
        event_at: NOW.into(),
    }
}

pub(super) fn created_agent(
    result: AgentAdmissionResult,
) -> layer2_core::sandbox::store::AgentCreation {
    match result {
        AgentAdmissionResult::Created(creation) => creation,
        AgentAdmissionResult::Existing(_) => panic!("expected a fresh agent admission"),
    }
}

pub(super) fn agent_for_worker(id: &str, ready_at: &str) -> Agent {
    let (_, mut agent) = worktree_and_agent(&SandboxId("sbx_agent_worker".into()));
    agent.id = AgentId(id.into());
    agent.worktree_id = WorktreeId(format!("wkt_{id}"));
    agent.creation_key = format!("create-{id}");
    agent.work.ready_at = ready_at.into();
    agent
}

pub(super) async fn claimed_agent_work_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> (Sandbox, Worktree, Agent) {
    let claim = claim_startup_fixture(store, suffix).await;
    (claim.sandbox, claim.worktree, claim.agent)
}

pub(super) async fn claim_startup_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> layer2_core::sandbox::store::AgentStartupClaim {
    let runtime = layer2_core::sandbox::RuntimeBinding {
        boot_id: Some("0123456789abcdef0123456789abcdef".into()),
        runtime_id: format!("runtime-{suffix}"),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    };
    let home = super::native_home_fixture::native_home;
    claim_startup_fixture_bound(store, suffix, runtime, home).await
}

/// Claim startup with the parent runtime binding and Home its numbered Ready will record.
pub(super) async fn claim_startup_fixture_bound(
    store: &MongoSandboxStore,
    suffix: &str,
    runtime: layer2_core::sandbox::RuntimeBinding,
    home: fn(&SandboxId) -> layer2_core::sandbox::SandboxHome,
) -> layer2_core::sandbox::store::AgentStartupClaim {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};

    let mut parent = sandbox(&format!("sbx_agent_work_{suffix}"));
    parent.name = suffix.into();
    parent.runtime = Some(runtime);
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(Box::new(home(&parent.id)));
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(
        &parent,
        &format!("wks_agent_work_{suffix}"),
        &format!("agent-work-{suffix}"),
    );
    store.create_workspace(workspace.clone()).await.unwrap();
    let id = format!("agent_work_{suffix}");
    let key = format!("create-agent-work-{suffix}");
    let mut admission = agent_admission(&workspace, &key, &id);
    // Preserve the existing worker fixture's profile while recording the
    // admitted startup identity and explicit no-prompt command witnesses.
    admission.profile = worktree_and_agent(&parent.id).1.profile;
    admission.profile.digest =
        layer2_core::profiles::content_digest(&admission.profile.content).unwrap();
    let created = created_agent(store.admit_agent(admission).await.unwrap());
    let agent = created.agent;
    assert_eq!(agent.id, AgentId(format!("agt_{id}")));
    assert_eq!(agent.worktree_id, WorktreeId(format!("wkt_{id}")));
    assert_eq!(agent.conversation.first_message, None);
    assert_eq!(agent.conversation.last_seq, created.initial_log.seq);
    let persisted = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    for witness in [
        "startup_command",
        "startup_command_hold",
        "startup_first_input",
        crate::store::agent_admission::ADMISSION_INPUT,
    ] {
        assert_eq!(persisted.get(witness), Some(&Bson::Null), "{witness}");
    }
    let buckets = [layer2_core::sandbox_shard_id(parent.id.as_str())];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 100, filter).await.unwrap();
    let candidate = page
        .candidates
        .iter()
        .find(|candidate| candidate.id == agent.id)
        .unwrap();
    let claim = store
        .claim_in(&scope, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claim.agent.id, agent.id);
    assert_eq!(claim.worktree.id, created.worktree.id);
    assert_eq!(claim.sandbox.id, parent.id);
    claim
}

pub(super) async fn replace_agent_fixture(store: &MongoSandboxStore, agent: &Agent) {
    let result = store
        .agents
        .update_one(
            doc! { "_id": agent.id.as_str() },
            doc! { "$set": agent_replacement_fields(agent).unwrap() },
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

pub(super) async fn replace_worktree_fixture(store: &MongoSandboxStore, worktree: &Worktree) {
    let result = store
        .worktrees
        .update_one(
            doc! { "_id": worktree.id.as_str() },
            doc! { "$set": worktree_replacement_fields(worktree).unwrap() },
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

pub(super) fn advance_claimed_agent(claimed: &Agent) -> Agent {
    assert_eq!(
        claimed.operation_lease().unwrap().op_kind,
        MajorOpKind::StartAgent
    );
    let mut next = claimed.clone();
    next.work.resolved_skills = Some(Vec::new());
    next.revision += 1;
    next
}
