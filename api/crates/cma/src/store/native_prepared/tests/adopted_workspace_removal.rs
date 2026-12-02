use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::sandbox::native_prepared::prepared_worktree_branch;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
    InitializeWorkspaceRequest, InitializeWorkspaceResponse, MutationProvenance,
    PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    PublishedWorkspace, PurgeAgentSlotReceipt, PurgeAgentSlotResponse, RemoveWorkspaceReceipt,
    RemoveWorkspaceRequest, RemoveWorkspaceResponse, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationUpdate, ResourceReading, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection,
    RuntimeLifecycle, RuntimeObservation, RuntimeStatus, SandboxAdapter, SandboxSpec,
};
use mongodb::bson::{serialize_to_document, DateTime};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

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
    let workspace_id = &record.payload.workspaces[0].id;

    let request = admission(&store, &plan, "owner", "adopted-removal").await;
    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let material = ManagedSandboxCredentials::provided_material(
        &record.payload.id,
        &request.sandbox.owner,
        &request.sandbox.credential.effective_reaches(),
        &key,
    )
    .unwrap();
    let credential = material.authority.clone();
    let custody = store.create_credential_custody_fixture().await;
    custody.insert(material.clone()).await.unwrap();
    let mut sandbox = request.sandbox;
    sandbox.credential.source = material.source;
    let request =
        SandboxAdmission::new(sandbox, request.name, request.live_limit, request.event_at).unwrap();
    let SandboxAdmissionResult::Created(admitted) = admit_at(&store, request, NOW).await.unwrap()
    else {
        panic!("expected a fresh prepared adoption");
    };
    assert_eq!(admitted.id, record.payload.id);
    let ctx = store
        .read_admitted_sandbox_operation(
            &admitted.id,
            layer2_core::sandbox_shard_id(admitted.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(Some(&ctx.lease), admitted.operation_lease());
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let lineage = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    let member = &lineage.reserved.workspaces[0].agents[0];
    let agent_id = member.id.clone();
    let worktree_id = member.worktree_id.clone();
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
                &custody,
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
    let parent = store.get_sandbox(&admitted.id).await.unwrap().unwrap();
    assert_eq!(parent.status, SandboxStatus::Active);
    let ready = store.get_workspace(workspace_id).await.unwrap().unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(
        ready.id.as_str(),
        initialized.receipt.workspace.workspace_id
    );
    seed_settled_child_delete(&store, &agent_id, &worktree_id, &at).await;

    let removing = store
        .begin_workspace_removal(workspace_id, &ready.owner, at)
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let receiver = Arc::new(RemovalReceiver {
        parent,
        initialized,
        requests: Mutex::new(Vec::new()),
    });
    let store = Arc::new(store);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: receiver.clone(),
        },
        WorkspaceWorkerConfig::new("adopted-removal", "prepared-fixture"),
    );
    let result = worker.run_one(workspace_id, SystemTime::now()).await;
    {
        let requests = receiver.requests.lock().unwrap();
        let [remove] = requests.as_slice() else {
            panic!(
                "expected one RemoveWorkspace request, got {} ({result:?})",
                requests.len()
            );
        };
        assert!(
            remove.authority_fence > receiver.initialized.authority_fence,
            "first RemoveWorkspace fence {} did not exceed warm InitializeWorkspace fence {}",
            remove.authority_fence,
            receiver.initialized.authority_fence,
        );
        assert_eq!(
            remove.request.workspace_id,
            receiver.initialized.receipt.workspace.workspace_id
        );
    }
    assert!(result.unwrap());
    assert_eq!(
        store
            .get_workspace(workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed,
    );
    client.database(&name).drop().await.unwrap();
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
            doc! { "_id": warm.id.as_str(), "state": "ready" },
            doc! { "$set": {
                (workspace_proof::FIELD): serialize_to_document(&proof).unwrap(),
                "lease_token": {
                    "holder": "prepared-fixture", "operation_id": operation,
                    "originating_fence": 1_i64, "fence": 9_i64,
                },
            }},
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

struct RemovalReceiver {
    parent: Sandbox,
    initialized: InitializeWorkspaceResponse,
    requests: Mutex<Vec<RemoveWorkspaceRequest>>,
}

#[async_trait::async_trait]
impl SandboxAdapter for RemovalReceiver {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        let parent = &self.parent;
        let runtime = parent.runtime.as_ref().unwrap();
        assert_eq!(request.handle.as_str(), runtime.runtime_id);
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: parent.id.to_string(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: "4".into(),
                lifecycle: RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            },
            status: Some(RuntimeStatus {
                sandbox_id: parent.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                home_identity: parent
                    .lifecycle
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap()
                    .identity()
                    .unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
                installation_ready: true,
                credential_ready: true,
                agent_browser: false,
                agent_filesystem: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
                restore_pending: false,
                agent_processes: 0,
            }),
        }))
    }

    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        request: &RemoveWorkspaceRequest,
    ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
        self.requests.lock().unwrap().push(request.clone());
        let warm_fence = self.initialized.authority_fence;
        if request.authority_fence < warm_fence {
            return Err(AdapterError::StaleFence {
                current_fence: warm_fence,
            });
        }
        Ok(RemoveWorkspaceResponse::new(
            request.authority_fence,
            RemoveWorkspaceReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                workspace_id: request.request.workspace_id.clone(),
            },
        ))
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("retained Workspace removal does not provision a runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("the adopted Agent is already deleted")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("retained Workspace removal does not sample capacity")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Workspace removal retains the Sandbox runtime")
    }
}
