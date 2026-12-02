use super::*;
use crate::auth::persistence::SecretValue;
use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{
    ColdCreateReceipt, PreparedCreateLineage, PreparedCreateReceipt,
};
use crate::sandbox::{CredentialIssuance, CredentialMaterial, IssuanceIdentity, IssuanceState};
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimeReceipt, BootstrapRuntimeResponse, PrepareAgentResourcesReceipt,
    PrepareAgentResourcesResponse, PreparedAgentResources, PublishedWorkspace,
};
use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};
use mongodb::options::ClientOptions;
use std::future::Future;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_machine_activation_records_origin_without_authorizing_updates() {
    let (client, name, store) = database().await;
    first_machine_activations(client, &name, store, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn first_machine_activation_reconciles_a_lost_commit_acknowledgement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("cma_machine_activation_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    first_machine_activations(client, &name, store, true).await;
}

async fn first_machine_activations(
    client: mongodb::Client,
    name: &str,
    mut store: MongoSandboxStore,
    ambiguous_commit: bool,
) {
    let database = client.database(name);
    let machine = machine_tests::machine_plan();
    let agent_image = plan().warm.runtime_version;
    store = store
        .with_managed_runtime_version(agent_image.clone())
        .with_machine_runtime_version(Some(machine.warm.runtime_version.clone()));
    store.runtime_image_origin_enabled = true;
    store.fresh_machine_image_origin_enabled = true;
    open_ready_fixture::install_admission_routing(&store);
    let custody = store.create_credential_custody_fixture().await;
    let mut operations = crate::store::MongoAgentLifecycleStore::open(&database)
        .await
        .unwrap();

    for (key, enabled, prepared) in [
        ("old", false, false),
        ("cold", true, false),
        ("prepared", true, true),
    ] {
        operations.fresh_machine_image_origin_enabled = enabled;
        let owner = SubjectId::new(key);
        let input = lifecycle_input(&machine);
        let (mut profile, mut workspace) = actual_profiles(&machine);
        workspace.id =
            private_workspace_profile_id(&owner, &format!("agent-manager:{key}:workspace"))
                .unwrap();
        profile.id =
            private_sandbox_profile_id(&owner, &format!("agent-manager:{key}:sandbox")).unwrap();
        profile.content = crate::agent_lifecycle::canary_sandbox_content(
            &input,
            WorkspaceProfileRef::new(workspace.id.clone(), workspace.revision),
        )
        .unwrap();
        profile.digest = content_digest(&profile.content).unwrap();
        let crate::store::CreateResult::Created(operation_id) =
            operations.create(&owner, key, input).await.unwrap()
        else {
            panic!("expected a new lifecycle operation");
        };
        let lifecycle = operations.claim(&operation_id).await.unwrap().unwrap();
        let lease = lifecycle.lease().unwrap();
        let exact_plan = NativePreparedPlan::new(
            profile.content.clone(),
            workspace.content.clone(),
            machine.warm.workspaces[0].agents[0].content.clone(),
            profile.content.integration_connection_services(),
            machine.warm.runtime_version.clone(),
            machine.warm.execution,
            machine.home_policy.clone(),
        )
        .unwrap();
        let prepared_home = if prepared {
            store
                .reconcile_native_prepared_class(Some(&exact_plan), 1, NOW, true)
                .await
                .unwrap();
            Some(machine_tests::ready_machine(&store).await.payload)
        } else {
            None
        };
        let mut request = sandbox_admission_with_profiles(
            &store,
            &exact_plan,
            key,
            key,
            operation_id,
            (profile, workspace),
        )
        .await
        .with_lifecycle_lease(&lease.token);
        request.sandbox.id = layer2_core::SandboxId::generate();
        let request = SandboxAdmission::new(
            request.sandbox,
            request.name,
            request.live_limit,
            request.event_at,
        )
        .unwrap()
        .with_lifecycle_lease(&lease.token);
        let SandboxAdmissionResult::Created(mut sandbox) =
            admit_at(&store, request, NOW).await.unwrap()
        else {
            panic!("expected a new Sandbox");
        };
        if let Some(prepared_home) = prepared_home {
            assert_eq!(sandbox.id, prepared_home.id);
            assert_eq!(sandbox.runtime, prepared_home.runtime);
        } else {
            assert!(sandbox.runtime.is_none());
            let mut warm = WarmSandbox::new(machine.warm.clone(), NOW.into()).unwrap();
            warm.id = sandbox.id.clone();
            let provisioned = ready(Record {
                payload: warm,
                plan: machine.clone(),
                ownership: None,
            });
            sandbox.runtime = provisioned.payload.runtime;
            sandbox.lifecycle.home = provisioned.payload.home;
        }
        assert!(sandbox.lifecycle.runtime_image_origin.is_none());
        operations
            .mark_sandbox(&lease, sandbox.id.as_str())
            .await
            .unwrap();
        let original_image = sandbox.profile.content.runtime_image.clone();
        let original_home = sandbox.lifecycle.home.clone();
        let mut ctx = store
            .read_admitted_sandbox_operation(
                &sandbox.id,
                layer2_core::sandbox_shard_id(sandbox.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        sandbox.lifecycle.runtime_generation_high_water = 1;
        sandbox.revision += 1;
        seed_create_snapshot(&store, &mut sandbox, &ctx).await;
        let proof = if prepared {
            assert_eq!(ctx.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
            CreateProof::Prepared(Box::new(
                store
                    .read_owned_prepared_create(&sandbox)
                    .await
                    .unwrap()
                    .unwrap(),
            ))
        } else {
            assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
            let (stored, workspace_id, workspace) = store
                .read_cold_create_workspace(&ctx)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stored, sandbox);
            CreateProof::Cold(workspace_id, Box::new(workspace))
        };
        let credential = issue_create_credential(&custody, &sandbox, &ctx).await;
        let at = layer2_core::now_rfc3339();
        let events_before = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
        if enabled {
            let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
            ctx.lease.lease_until_ms = now_ms - 1_000;
            seed_create_snapshot(&store, &mut sandbox, &ctx).await;
            assert_eq!(
                proof
                    .publish(&store, &custody, &sandbox, &ctx, &credential, &at)
                    .await
                    .unwrap(),
                Confirmed::Superseded
            );
            let expired = ctx.clone();
            ctx.lease = expired
                .lease
                .take_over(
                    "replacement-worker".into(),
                    mongodb::bson::DateTime::now().timestamp_millis(),
                )
                .unwrap();
            assert_eq!(ctx.lease.op_id, expired.lease.op_id);
            assert_eq!(ctx.lease.deadline_at_ms, expired.lease.deadline_at_ms);
            assert_eq!(ctx.lease.op_fence, expired.lease.op_fence + 1);
            seed_create_snapshot(&store, &mut sandbox, &ctx).await;
            let mut stale_parent = sandbox.clone();
            stale_parent.hydrate_operation_lease(Some(expired.lease.clone()));
            assert_eq!(
                proof
                    .publish(&store, &custody, &stale_parent, &expired, &credential, &at)
                    .await
                    .unwrap(),
                Confirmed::StaleFence
            );
            assert_eq!(
                store.get_sandbox(&sandbox.id).await.unwrap().as_ref(),
                Some(&sandbox)
            );
            assert_eq!(
                store.sandbox_events(&sandbox.id, 0, 10).await.unwrap(),
                events_before
            );
        }
        let publish = || proof.publish(&store, &custody, &sandbox, &ctx, &credential, &at);
        let committed = if enabled && ambiguous_commit {
            let committed = commit_without_ack(&client, name, publish()).await;
            assert_eq!(committed, Confirmed::Replayed(()));
            committed
        } else {
            publish().await.unwrap()
        };
        assert!(matches!(
            committed,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ));
        assert_eq!(publish().await.unwrap(), Confirmed::Replayed(()));
        let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Provisioning,
                        to: SandboxStatus::Active
                    }
                ))
                .count(),
            1
        );
        let restarted = MongoSandboxStore::open(&client, name).await.unwrap();
        let activated = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(activated.status, SandboxStatus::Active);
        assert_eq!(activated.operation_lease(), Some(&ctx.lease));
        assert_eq!(activated.profile.content.runtime_image, original_image);
        assert_eq!(activated.lifecycle.home, original_home);
        assert_eq!(
            activated.lifecycle.runtime_image_origin,
            enabled.then_some(SandboxRuntimeImageOrigin::ManagedMachine)
        );
        let latest_machine = format!("registry.example/omarchy@sha256:{}", "d".repeat(64));
        let released = Arc::new(PinnedReleasedRuntime::new(
            agent_image.clone(),
            Some(latest_machine.clone()),
        ));
        let updates =
            SandboxRuntimeUpdateService::with_released(Arc::new(store.clone()), released.clone());
        assert_eq!(
            updates.latest_version_for(&activated).as_deref(),
            Some(if enabled {
                latest_machine.as_str()
            } else {
                agent_image.as_str()
            })
        );
        assert!(!updates.can_update_to(&activated, &latest_machine));
        assert!(activated.runtime_update_request().is_none());
        assert!(activated.pending_followup_update().is_none());
        assert!(store
            .managed_runtime_for_release(&activated, &released.snapshot())
            .is_none());
        assert!(activated.runtime_update_request().is_none());
    }

    database.drop().await.unwrap();
}

async fn seed_create_snapshot(
    store: &MongoSandboxStore,
    sandbox: &mut Sandbox,
    ctx: &OperationContext,
) {
    sandbox.hydrate_operation_lease(Some(ctx.lease.clone()));
    let mut fields = sandbox_replacement_fields(sandbox).unwrap();
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&ctx.lease).unwrap(),
    );
    let seeded = store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str(), "status": "provisioning"},
            doc! {"$set": fields},
        )
        .await
        .unwrap();
    assert_eq!(seeded.matched_count, 1);
}

async fn issue_create_credential(
    custody: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    ctx: &OperationContext,
) -> SandboxCredentialAuthority {
    let now = std::time::SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    let mint = CredentialIssuance {
        operation_id: ctx.keys().credential_issuance_key().to_string(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: ctx.lease.owner_member.clone(),
        original_fence: ctx.lease.originating_fence(),
        created_at: at.clone(),
        next_check_at: lease_deadline(),
        state: IssuanceState::Unknown,
    };
    let material = CredentialMaterial {
        source: sandbox.credential.source.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture-provider-receipt".into(),
            provider_state_version: 1,
            issued_at: at,
            expires_at: lease_deadline(),
            grant_fingerprint: "c".repeat(64),
        },
        value: SecretValue::new("example".into()),
        github_route: None,
    };
    let fence = CredentialIssuanceFence::Create(ctx);
    assert!(custody
        .reserve_issued_credential(sandbox, fence, &mint)
        .await
        .unwrap());
    custody
        .accept_issued_credential(sandbox, fence, &mint, &material)
        .await
        .unwrap();
    material.authority
}

enum CreateProof {
    Cold(WorkspaceId, Box<WorkspaceProfileSnapshot>),
    Prepared(Box<PreparedCreateLineage>),
}

impl CreateProof {
    async fn publish(
        &self,
        store: &MongoSandboxStore,
        custody: &MongoSandboxCredentialStore,
        parent: &Sandbox,
        ctx: &OperationContext,
        credential: &SandboxCredentialAuthority,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        match self {
            Self::Cold(id, profile) => {
                let name = profile.content.workspace_name().unwrap();
                let response = BootstrapRuntimeResponse::new(
                    ctx.lease.op_fence,
                    BootstrapRuntimeReceipt {
                        rt_op_id: ctx.keys().supervisor_operation_key("bootstrap").to_string(),
                        default_workspace: PublishedWorkspace {
                            workspace_id: id.to_string(),
                            path: format!("/home/cma/{name}"),
                            name,
                            resolved_commit: "a".repeat(40),
                            source_commit: None,
                        },
                        install_commands: vec![],
                    },
                );
                let receipt = ColdCreateReceipt::for_publication_fixture(
                    parent.clone(),
                    credential.clone(),
                    response,
                    id.clone(),
                    profile.as_ref().clone(),
                );
                store.commit_cold_create(ctx, custody, receipt, at).await
            }
            Self::Prepared(lineage) => {
                let workspace = &lineage.reserved.workspaces[0];
                let member = &workspace.agents[0];
                let tree = store.get_worktree(&member.worktree_id).await?.unwrap();
                let receipt = PreparedCreateReceipt {
                    parent: parent.clone(),
                    lineage: lineage.as_ref().clone(),
                    credential: credential.clone(),
                    resources: PrepareAgentResourcesResponse::new(
                        ctx.lease.op_fence,
                        PrepareAgentResourcesReceipt {
                            rt_op_id: ctx
                                .keys()
                                .supervisor_operation_key("prepare_agent_resources")
                                .to_string(),
                            resources: PreparedAgentResources {
                                agent_id: layer3_adapter::AgentSlot::new(member.id.as_str()),
                                worktree_path: tree.path,
                                branch: crate::sandbox::native_prepared::prepared_worktree_branch(
                                    parent.id.as_str(),
                                ),
                                base_commit: workspace.resolved_commit.clone().unwrap(),
                                home: format!("/home/cma/.cma/agents/{}/home", member.id),
                            },
                            conversation_id: layer3_adapter::ConversationId::new(
                                member.conversation_id.as_deref().unwrap(),
                            ),
                            output_stream_id: uuid::Uuid::from_u128(1),
                        },
                    ),
                };
                store
                    .commit_prepared_create(ctx, custody, receipt, at)
                    .await
            }
        }
    }
}

async fn commit_without_ack(
    client: &mongodb::Client,
    app_name: &str,
    publish: impl Future<Output = Result<Confirmed<()>, SandboxStoreError>>,
) -> Confirmed<()> {
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 5_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous first activation",
                },
            },
        })
        .await
        .unwrap();
    let result = publish.await;
    let disabled = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(
        disabled
            .get_i64("count")
            .or_else(|_| disabled.get_i32("count").map(i64::from))
            .unwrap()
            >= 5,
        "commit fault must be exercised"
    );
    result.unwrap()
}
