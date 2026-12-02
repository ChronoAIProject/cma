use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::sandbox::native_prepared::prepared_worktree_branch;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::store::MongoSandboxCredentialStore;
use layer2_core::resource_access::ResourceActor;
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::{DeterministicKeyTree, WorkspaceId};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
    InitializeWorkspaceRequest, InitializeWorkspaceResponse, MutationProvenance,
    PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    PublishedWorkspace, PurgeAgentSlotReceipt, PurgeAgentSlotResponse, RuntimeIdentity,
    WorkspacePlan,
};
use layer3_adapter::AgentSlot;
use mongodb::bson::{serialize_to_document, DateTime};
use std::sync::Arc;
use std::time::SystemTime;

mod receiver;
use receiver::RemovalReceiver;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_adopted_workspace_removal_exceeds_warm_initialization_fence() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let initialized = seed_warm_initialization(&store, &record).await;
    let token = store
        .native_prepared
        .update_one(
            doc! { "_id": record.payload.id.as_str(), "state": "ready" },
            doc! { "$set": {"lease_token": {
                "holder": "prepared-fixture",
                "operation_id": format!("native-preparation:{}", record.payload.id),
                "originating_fence": 1_i64, "fence": 9_i64,
            }}},
        )
        .await
        .unwrap();
    assert_eq!(token.matched_count, 1);

    let mut lifecycle = lifecycle_input(&plan);
    lifecycle.setup_message = Some("Use the retained workspace".into());
    lifecycle.actor = Some(ResourceActor::Human {
        subject: SubjectId::new("owner"),
    });
    let request =
        admit_lifecycle_fixture(&store, &plan, "owner", "adopted-removal", lifecycle).await;
    let mut sandbox = request.sandbox;
    let (custody, credential) =
        install_fixture_credential(&store, &record.payload.id, &mut sandbox).await;
    let request =
        SandboxAdmission::new(sandbox, request.name, request.live_limit, request.event_at).unwrap();
    let SandboxAdmissionResult::Created(admitted) = admit_at(&store, request, NOW).await.unwrap()
    else {
        panic!("expected a fresh prepared adoption");
    };
    assert_eq!(admitted.id, record.payload.id);
    let ctx = admitted_operation(&store, &admitted.id).await;
    assert_eq!(Some(&ctx.lease), admitted.operation_lease());
    assert_eq!(ctx.lease.originating_fence(), 10);
    publish_and_remove(
        store,
        &custody,
        credential,
        ctx,
        initialized,
        "Prepared test",
    )
    .await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_removal_of_historically_claimed_workspace_exceeds_warm_initialization_fence() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let mut sandbox = store
        .claimed_prepared_create_fixture(
            crate::store::sandbox_admission_mongo_integration_tests::sandbox(
                "sbx_prepared",
                "historical",
            ),
        )
        .await;
    let claim_id = doc! {"_id": sandbox.id.as_str(), "state": "claimed"};
    let claimed = store
        .native_prepared
        .find_one(claim_id)
        .await
        .unwrap()
        .unwrap();
    assert!(!claimed.contains_key("lease_token"));
    let record = read(&claimed).unwrap();
    let initialized = seed_warm_initialization(&store, &record).await;
    let (custody, credential) =
        install_fixture_credential(&store, &record.payload.id, &mut sandbox).await;
    let initial = store
        .stage_prepared_create_fixture(&sandbox, &layer2_core::now_rfc3339(), true)
        .await;
    assert_eq!(initial.lease.op_fence, 1);

    let workspace = &record.payload.workspaces[0];
    let agent = &workspace.agents[0];
    for (rows, id) in [
        (&store.workspaces, workspace.id.as_str()),
        (&store.worktrees, agent.worktree_id.as_str()),
    ] {
        let child = rows.find_one(doc! {"_id": id}).await.unwrap().unwrap();
        let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
            child.get_document("op_lease").unwrap().clone(),
        )
        .unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
        assert_eq!(lease.op_fence, 1);
    }

    // Model a previously admitted parent whose takeover eventually reached the warm slot fence.
    let replaced = store.sandboxes.update_one(
        doc! {"_id": sandbox.id.as_str(), "op_lease": serialize_to_document(&initial.lease).unwrap()},
        doc! {"$set": {"op_lease.op_fence": 8_i64, "op_lease.admitted_fence": 1_i64}},
    ).await.unwrap();
    assert_eq!(replaced.matched_count, 1);
    let ctx = admitted_operation(&store, &sandbox.id).await;
    assert_eq!(ctx.lease.op_fence, 8);
    assert_eq!(ctx.lease.originating_fence(), 1);
    assert_eq!(
        ctx.keys()
            .supervisor_operation_key("prepare_agent_resources"),
        initial
            .keys()
            .supervisor_operation_key("prepare_agent_resources")
    );
    publish_and_remove(
        store,
        &custody,
        credential,
        ctx,
        initialized,
        "Prepared fixture",
    )
    .await;
    client.database(&name).drop().await.unwrap();
}

async fn assert_onboarding_replay(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &layer2_core::sandbox::Workspace,
    agent_id: &layer2_core::AgentId,
    worktree_id: &layer2_core::WorktreeId,
    profile: AgentProfileSnapshot,
    title: &str,
    command: &AdmissionReceipt,
) {
    use layer2_core::sandbox::store::{AgentAdmission, AgentAdmissionResult, AgentAdmissionStore};
    use layer2_core::sandbox::{AgentOrigin, FirstMessagePurpose, FirstMessageRecord};
    let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
        panic!("expected the prepared lifecycle origin");
    };
    let origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.clone(),
    };
    let digest = layer2_core::profiles::content_digest(&origin).unwrap();
    let creation_key = format!("lifecycle:{digest}");
    let event_at = layer2_core::now_rfc3339();
    let mut first = FirstMessageRecord::new(
        creation_key.clone(),
        "Use the retained workspace".to_owned(),
        &event_at,
    )
    .unwrap();
    first.purpose = Some(FirstMessagePurpose::Setup);
    let admission = AgentAdmission {
        binding: None,
        created_by: Some(ResourceActor::Human {
            subject: parent.owner.clone(),
        }),
        owner: parent.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: layer2_core::AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        profile: profile.clone(),
        capabilities: crate::sandbox::runtime_capabilities(
            layer3_adapter::RuntimeContract::V4.capabilities(),
        ),
        title: Some(title.into()),
        first_message: Some(first),
        origin,
        creation_key,
        event_at,
    };
    let Some(AgentAdmissionResult::Existing(creation)) =
        store.replay_agent_admission(&admission).await.unwrap()
    else {
        panic!("expected the original prepared Agent and command");
    };
    assert_eq!(&creation.agent.id, agent_id);
    assert_eq!(&creation.worktree.id, worktree_id);
    assert_eq!(creation.agent.profile, profile);
    let first = creation.agent.conversation.first_message.unwrap();
    let binding = first.common_binding.expect("retained onboarding binding");
    assert_eq!(binding.receipt(), command);
    let matching_agents = store
        .agents
        .count_documents(doc! {"workspace_id": workspace.id.as_str()})
        .await
        .unwrap();
    assert_eq!(matching_agents, 1);
    let matching_commands = store
        .agent_commands
        .count_documents(doc! {"_id": command.envelope.command_id.as_str()})
        .await
        .unwrap();
    assert_eq!(matching_commands, 1);
}

async fn install_fixture_credential(
    store: &MongoSandboxStore,
    target: &layer2_core::SandboxId,
    sandbox: &mut Sandbox,
) -> (MongoSandboxCredentialStore, SandboxCredentialAuthority) {
    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let material = ManagedSandboxCredentials::provided_material(
        target,
        &sandbox.owner,
        &sandbox.credential.effective_reaches(),
        &key,
    )
    .unwrap();
    sandbox.credential.source = material.source.clone();
    let credential = material.authority.clone();
    let custody = store.create_credential_custody_fixture().await;
    custody.insert(material).await.unwrap();
    (custody, credential)
}

async fn admitted_operation(
    store: &MongoSandboxStore,
    sandbox: &layer2_core::SandboxId,
) -> OperationContext {
    let ctx = store
        .read_admitted_sandbox_operation(sandbox, layer2_core::sandbox_shard_id(sandbox.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    ctx
}

async fn publish_and_remove(
    store: MongoSandboxStore,
    custody: &MongoSandboxCredentialStore,
    credential: SandboxCredentialAuthority,
    ctx: OperationContext,
    initialized: InitializeWorkspaceResponse,
    title: &str,
) {
    let workspace_id = WorkspaceId(initialized.receipt.workspace.workspace_id.clone());
    let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let lineage = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    let owned_profile = lineage.agent_profile.clone();
    let warm_profile_id = lineage.reserved.plan.workspaces[0].agents[0].id.clone();
    assert_ne!(owned_profile.id, warm_profile_id);
    let reserved_workspace = &lineage.reserved.workspaces[0];
    assert_eq!(reserved_workspace.id, workspace_id);
    let member = &reserved_workspace.agents[0];
    let agent_id = member.id.clone();
    let worktree_id = member.worktree_id.clone();
    let staged_agent = store
        .agents
        .find_one(doc! {"_id": agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let command: AdmissionReceipt = mongodb::bson::deserialize_from_document(
        staged_agent
            .get_document("startup_command")
            .unwrap()
            .clone(),
    )
    .unwrap();
    let resources = PrepareAgentResourcesResponse::new(
        ctx.lease.op_fence,
        PrepareAgentResourcesReceipt {
            rt_op_id: ctx
                .keys()
                .supervisor_operation_key("prepare_agent_resources")
                .to_string(),
            resources: PreparedAgentResources {
                agent_id: AgentSlot::new(agent_id.as_str()),
                worktree_path: "/home/cma/workspace/.worktrees/wt-1".into(),
                branch: prepared_worktree_branch(parent.id.as_str()),
                base_commit: initialized.receipt.workspace.resolved_commit.clone(),
                home: format!("/home/cma/.cma/agents/{agent_id}/home"),
            },
            conversation_id: layer3_adapter::ConversationId::new(
                member.conversation_id.as_deref().unwrap(),
            ),
            output_stream_id: uuid::Uuid::from_u128(1),
        },
    );
    let at = layer2_core::now_rfc3339();
    assert!(matches!(
        store
            .commit_prepared_create(
                &ctx,
                custody,
                PreparedCreateReceipt {
                    parent,
                    lineage,
                    credential,
                    resources
                },
                &at,
            )
            .await
            .unwrap(),
        Confirmed::Applied(())
    ));
    let parent = store.get_sandbox(&ctx.sandbox_id).await.unwrap().unwrap();
    assert_eq!(parent.status, SandboxStatus::Active);
    let ready = store.get_workspace(&workspace_id).await.unwrap().unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(
        ready.id.as_str(),
        initialized.receipt.workspace.workspace_id
    );
    assert_onboarding_replay(
        &store,
        &parent,
        &ready,
        &agent_id,
        &worktree_id,
        owned_profile,
        title,
        &command,
    )
    .await;
    seed_settled_child_delete(&store, &agent_id, &worktree_id, &at).await;

    let removing = store
        .begin_workspace_removal(&workspace_id, &ready.owner, at)
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let receiver = Arc::new(RemovalReceiver::new(parent, initialized));
    let store = Arc::new(store);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: receiver.clone(),
        },
        WorkspaceWorkerConfig::new("adopted-removal", "prepared-fixture"),
    );
    let result = worker.run_one(&workspace_id, SystemTime::now()).await;
    receiver.assert_first_removal(&result);
    assert!(result.unwrap());
    assert_eq!(
        store
            .get_workspace(&workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed,
    );
}

async fn seed_warm_initialization(
    store: &MongoSandboxStore,
    record: &Record,
) -> InitializeWorkspaceResponse {
    let warm = &record.payload;
    let workspace = &warm.workspaces[0];
    let runtime = warm.runtime.as_ref().unwrap();
    let operation = format!("native-preparation:{}", warm.id);
    let rt_op_id = DeterministicKeyTree::new(warm.id.as_str(), &operation, 1)
        .supervisor_operation_key("initialize-workspace")
        .to_string();
    let execution = warm.plan.execution;
    let request = InitializeWorkspaceRequest::new_v4(
        6,
        InitializeWorkspacePayload {
            rt_op_id: rt_op_id.clone(),
            workspace: WorkspacePlan {
                workspace_id: workspace.id.to_string(),
                name: "workspace".into(),
                source: layer3_adapter::WorkspaceSource::Init,
                clone_depth: execution.clone_depth,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: Vec::new(),
                timeout_seconds: execution.command_timeout_seconds,
                total_timeout_seconds: execution.total_timeout_seconds,
                output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
            },
        },
        MutationProvenance {
            originating_fence: 1,
            workspace_id: None,
            runtime: RuntimeIdentity {
                sandbox_id: warm.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
                home_identity: warm
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap()
                    .identity()
                    .unwrap(),
            },
        },
    );
    let response = InitializeWorkspaceResponse::new(
        request.authority_fence,
        InitializeWorkspaceReceipt {
            rt_op_id,
            workspace: PublishedWorkspace {
                workspace_id: workspace.id.to_string(),
                name: "workspace".into(),
                path: "/home/cma/workspace".into(),
                resolved_commit: workspace.resolved_commit.clone().unwrap(),
                source_commit: None,
            },
            setup_commands: Vec::new(),
        },
    );
    let proof =
        NativePreparedWorkspaceProof::initialized(warm, &request, response.clone()).unwrap();
    let seeded = store
        .native_prepared
        .update_one(
            doc! {"_id": warm.id.as_str()},
            doc! {"$set": {(workspace_proof::FIELD): serialize_to_document(&proof).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(seeded.matched_count, 1);
    response
}

async fn seed_settled_child_delete(
    store: &MongoSandboxStore,
    agent_id: &layer2_core::AgentId,
    worktree_id: &layer2_core::WorktreeId,
    at: &str,
) {
    // Start the Workspace removal after its adopted child has already been purged.
    let mut agent = store.get_agent(agent_id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    let previous = agent.revision;
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(at.into());
    agent.revision += 1;
    agent.work.settle(at.into());
    let fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-child-delete".into(),
        MajorOpKind::DeleteAgent,
        "prepared-fixture".into(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    lease.op_fence = 32;
    let reply = PurgeAgentSlotResponse::new(
        lease.op_fence,
        PurgeAgentSlotReceipt {
            rt_op_id: lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("purge_agent_slot")
                .to_string(),
            slot: AgentSlot::new(agent.id.as_str()),
        },
    );
    let mut fields = fields;
    fields.insert("op_lease", serialize_to_document(&lease).unwrap());
    fields.insert(
        "agent_delete_finality",
        serialize_to_document(&reply).unwrap(),
    );
    fields.insert(
        "agent_settled_operation",
        doc! {
            "operation_id": &lease.op_id,
            "op_fence": i64::try_from(lease.op_fence).unwrap(),
            "observation_generation": i64::try_from(agent.revision).unwrap(),
        },
    );
    let updated = store
        .agents
        .update_one(
            doc! { "_id": agent_id.as_str(), "revision": i64::try_from(previous).unwrap() },
            doc! { "$set": fields },
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let mut tree = store.get_worktree(worktree_id).await.unwrap().unwrap();
    let previous = tree.revision;
    assert_eq!(tree.agent_id.as_ref(), Some(agent_id));
    tree.status = WorktreeStatus::Removed;
    tree.revision += 1;
    store.save_worktree(previous, tree).await.unwrap();
}
