use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentEffect;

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

async fn claim_startup_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> layer2_core::sandbox::store::AgentStartupClaim {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
    use layer2_core::sandbox::RuntimeBinding;

    let mut parent = sandbox(&format!("sbx_agent_work_{suffix}"));
    parent.name = suffix.into();
    parent.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: format!("runtime-{suffix}"),
        runtime_version: "fixture-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(
        &parent,
        &format!("wks_agent_work_{suffix}"),
        &format!("agent-work-{suffix}"),
    );
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut worktree, mut agent) = worktree_and_agent(&parent.id);
    agent.id = AgentId(format!("agt_agent_work_{suffix}"));
    worktree.id = WorktreeId(format!("wkt_agent_work_{suffix}"));
    worktree.workspace_id = workspace.id.clone();
    worktree.agent_id = Some(agent.id.clone());
    worktree.status = WorktreeStatus::Creating;
    worktree.base_commit = workspace.resolved_commit.clone().unwrap();
    agent.worktree_id = worktree.id.clone();
    agent.workspace_id = workspace.id;
    agent.creation_key = format!("create-agent-work-{suffix}");
    store.create_worktree(worktree).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    let mut row = Document::new();
    crate::store::agents::insert_startup_lease(&agent, &mut row).unwrap();
    let stored = store
        .agents
        .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": row})
        .await
        .unwrap();
    assert_eq!(stored.matched_count, 1);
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
    store
        .claim_in(&scope, candidate, now, None)
        .await
        .unwrap()
        .unwrap()
}

pub(super) fn ready_publication_claim(mut agent: Agent, conversation_id: &str) -> Agent {
    agent.conversation.conversation_id = Some(conversation_id.into());
    agent.conversation.runtime_generation = Some(1);
    agent.work.receipts = [
        (
            AgentEffect::AddWorktree,
            format!("worktree:{}:add:v1", agent.worktree_id),
        ),
        (
            AgentEffect::MaterializeHome,
            format!("agent:{}:home:create:v1", agent.id),
        ),
        (
            AgentEffect::OpenConversation,
            format!("agent:{}:open:v1", agent.id),
        ),
    ]
    .into_iter()
    .map(|(effect, operation_id)| AgentWorkReceipt {
        effect,
        operation_id,
        request_sha256: "a".repeat(64),
        completed_at: NOW.into(),
    })
    .collect();
    agent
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

pub(in crate::store) async fn ready_conversation_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> Agent {
    use layer2_core::sandbox::store::{AgentStartupPublication, AgentStartupReady};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
    };

    let claimed = claim_startup_fixture(store, suffix).await;
    let effect_key = claimed
        .lease
        .effect_keys(claimed.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let base = claimed.workspace.resolved_commit.clone().unwrap();
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.clone(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claimed.agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claimed.workspace.id.to_string(),
                name: claimed.worktree.name.clone(),
            },
            base: base.clone(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    let recorded = store.agents.update_one(
        doc! {"_id": claimed.agent.id.as_str()},
        doc! {"$set": {"startup_open_payload": mongodb::bson::serialize_to_document(&payload).unwrap()}},
    ).await.unwrap();
    assert_eq!(recorded.matched_count, 1);
    let proof = AgentStartupReady {
        agent_id: claimed.agent.id.clone(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claimed.lease.op_fence,
        runtime_generation: 1,
        conversation_id: format!("conversation-{suffix}"),
        worktree_path: claimed.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claimed.worktree.name),
        worktree_base_commit: base,
        effect_key,
    };
    assert_eq!(
        store
            .publish_startup_ready(&claimed, &proof, NOW)
            .await
            .unwrap(),
        AgentStartupPublication::Committed,
    );
    let ready = store.get_agent(&claimed.agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    ready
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
