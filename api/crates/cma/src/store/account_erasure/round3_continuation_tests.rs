//! Existing immutable parent declarations remain authority through erasure.
use super::*;
use crate::store::{trigger_definitions::integration_tests::seeded, MongoSandboxStore};
use layer2_core::{
    agent_ownership::{Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION},
    profiles::{
        AgentProfileSnapshot, AgentProfileStore, SandboxProfileSnapshot, SandboxProfileStore,
    },
    resource_access::{
        OrganizationOwnershipEvidence, ResourceActor, ResourceOwner, ResourcePolicyRecord,
    },
    sandbox::{
        self,
        store::{
            AgentAdmission, AgentAdmissionStore, AgentStartupPublication, AgentStartupReady,
            AgentWorkDiscovery, AgentWorkerStore, SandboxStore, SandboxStoreError,
            StartupWorkFilter, WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionStore,
        },
        AgentOrigin, SandboxOrigin, SandboxStatus, WorkspaceOrigin,
    },
    AgentId, RuntimeCapabilities, RuntimeCapability, WorktreeId,
};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
};
use mongodb::bson::{doc, Document};
use std::sync::Arc;
const NOW: &str = "2026-11-14T00:00:00Z";

pub(super) struct NoRuntime;
#[async_trait::async_trait]
impl sandbox::AgentRuntimeRegistry for NoRuntime {
    async fn resolve(
        &self,
        _: &sandbox::AgentRuntimeTarget,
    ) -> Result<sandbox::AgentRuntimeConnection, sandbox::AgentRuntimeError> {
        Err(sandbox::AgentRuntimeError::NotFound)
    }
    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), sandbox::AgentRuntimeError> {
        Ok(())
    }
}

async fn continuation(organization: bool, finish_erasure: bool) {
    let seed = seeded("round3_existing_declared_children").await;
    let db = seed.client.database(&seed.database);
    let store = Arc::new(
        crate::store::MongoSandboxStore::open(&seed.client, &seed.database)
            .await
            .unwrap(),
    );
    store.install_sandbox_admission_routing_fixture().unwrap();
    let revision = seed
        .profiles
        .sandbox_profile_revision(&seed.target.sandbox_profile.id, 1)
        .await
        .unwrap()
        .unwrap();
    let mut parent = crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox(
        "sbx_existing_installation",
    );
    parent.owner = SubjectId::new(if organization {
        "organization"
    } else {
        "visitor"
    });
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "fixture-profile-bootstrap".into(),
    };
    parent.profile = SandboxProfileSnapshot::from(&revision);
    tests::retain_workspace_fixture_runtime(&mut parent);
    parent.status = SandboxStatus::Provisioning;
    tests::idle_fixture_sandbox(&mut parent);
    parent.validate().unwrap();
    store.create_sandbox(parent.clone()).await.unwrap();
    if organization {
        let policy = ResourcePolicyRecord {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            owner: ResourceOwner::Organization {
                subject: parent.owner.clone(),
            },
            organization_evidence: Some(OrganizationOwnershipEvidence {
                issuer: "cma:authenticated-provider-binding-manager".into(),
                organization: parent.owner.clone(),
                admitted_by: ResourceActor::Api {
                    subject: SubjectId::new("unrelated-organization-administrator"),
                    delegation_id: None,
                },
                verified_at: NOW.into(),
            }),
            revision: 1,
        };
        db.collection::<Document>("resource_policies")
            .insert_one(crate::store::resource_access::records::policy_document(&policy).unwrap())
            .await
            .unwrap();
    }
    let mut cursor = Cursor::default();
    let mut inventory = ErasureInventory::default();
    if finish_erasure {
        let mut complete = false;
        for _ in 0..1000 {
            let batch = erase_records(
                &db,
                &[Target {
                    subject: &seed.owner,
                    inventory: &inventory,
                }],
                &mut cursor,
                NOW,
            )
            .await
            .unwrap();
            progress::acknowledge(&mut inventory, &batch, seed.owner.as_str());
            if !batch.has_more {
                complete = true;
                break;
            }
        }
        assert!(
            complete,
            "erasure must finish before testing retained continuations"
        );
        assert_eq!(
            seed.profiles
                .agent_profile(&seed.target.agent_profile.id)
                .await
                .unwrap()
                .unwrap()
                .owner
                .as_str(),
            layer2_core::DELETED_ACCOUNT_SUBJECT
        );
    } else {
        let mut batch = Batch::default();
        assert!(!barrier::ready(
            &db,
            &[Target {
                subject: &seed.owner,
                inventory: &inventory
            }],
            &mut cursor,
            Options {
                allocation_rollups_enabled: Some(false),
                agent_shared_observation: Some(false),
                retain_legal_consents: false,
                sandbox_claims: false,
                sandbox_claim_operations: None,
                drain_qualification: Some(TransactionDrainQualification::fixture()),
                billing_enabled: false,
                transaction_drain_minimum_secs: 120
            },
            &mut batch
        )
        .await
        .unwrap());
        assert!(batch.waiting);
    }
    let workspaces = sandbox::WorkspaceService::new(store.clone(), seed.profiles.clone());
    let reference = &parent.profile.content.workspace_profiles[0];
    let workspace = workspaces
        .create_profile_workspace(&parent, reference, 0)
        .await
        .expect("an existing Sandbox declaration survives a fenced or retired Profile");
    let mut wrong = reference.clone();
    wrong.revision += 1;
    assert!(matches!(
        workspaces
            .create_profile_workspace(&parent, &wrong, 0)
            .await,
        Err(sandbox::WorkspaceServiceError::OriginConflict)
    ));
    let mut manual = workspace.clone();
    let workspace = tests::publish_fixture_workspace_ready(&store, &parent, &workspace.id).await;
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let expected_parent = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.revision += 1;
    store
        .save_sandbox(expected_parent, parent.clone())
        .await
        .unwrap();
    manual.id = layer2_core::WorkspaceId::generate();
    manual.name = "new-manual-reference".into();
    manual.path = "/home/cma/new-manual-reference".into();
    manual.origin = WorkspaceOrigin::Manual;
    assert!(matches!(
        store
            .admit_catalogue_workspace(WorkspaceAdmission {
                binding: None,
                workspace: manual,
                kind: WorkspaceAdmissionKind::Manual,
                event_at: NOW.into()
            })
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    let exact = seed
        .profiles
        .agent_profile_revision(&seed.target.agent_profile.id, 1)
        .await
        .unwrap()
        .unwrap();
    let automatic = AgentAdmission {
        binding: None,
        created_by: None,
        owner: workspace.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile: AgentProfileSnapshot::from(&exact),
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        title: None,
        first_message: None,
        origin: AgentOrigin::WorkspaceProfile { index: 0 },
        creation_key: format!("workspace-profile:{}:0", workspace.id),
        event_at: NOW.into(),
    };
    let mut manual = automatic.clone();
    manual.origin = AgentOrigin::Manual;
    manual.creation_key = "manual-reference-after-fence".into();
    assert!(matches!(
        store.admit_catalogue_agent(manual).await,
        Err(SandboxStoreError::Conflict)
    ));
    let agents = sandbox::AgentService::new(
        store.clone(),
        seed.profiles.clone(),
        Arc::new(NoRuntime),
        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
    );
    assert_eq!(
        agents
            .reconcile_profile_agents(&parent.id)
            .await
            .expect("the existing Workspace's exact declared Agents remain admissible"),
        1
    );
    assert_eq!(
        agents.reconcile_profile_agents(&parent.id).await.unwrap(),
        0,
        "reconciliation remains idempotent"
    );
    if !finish_erasure {
        let mut complete = false;
        cursor.drain_until = Some(mongodb::bson::DateTime::from_millis(0));
        for _ in 0..1000 {
            let batch = erase_records(
                &db,
                &[Target {
                    subject: &seed.owner,
                    inventory: &inventory,
                }],
                &mut cursor,
                NOW,
            )
            .await
            .unwrap();
            progress::acknowledge(&mut inventory, &batch, seed.owner.as_str());
            if !batch.has_more {
                complete = true;
                break;
            }
        }
        assert!(
            complete,
            "erasure must finish after the declared children commit"
        );
    }
    assert!(store.get_sandbox(&parent.id).await.unwrap().is_some());
    assert!(seed
        .profiles
        .sandbox_profile_revision(&seed.target.sandbox_profile.id, 1)
        .await
        .unwrap()
        .is_some());
    assert!(seed
        .profiles
        .agent_profile_revision(&seed.target.agent_profile.id, 1)
        .await
        .unwrap()
        .is_some());
    finish_declared_agent_startup(&store, &parent.id).await;
    use sandbox::store::{SandboxInactivityPauseRequest, SandboxMaintenanceStore};
    // Profile Agent admission records the owner's activity on the Sandbox at
    // admission time; inactivity is measured a full interval after it (#1330).
    let activity = store
        .get_sandbox(&parent.id)
        .await
        .unwrap()
        .unwrap()
        .last_activity_at;
    let requested_at = layer2_core::rfc3339_at(
        std::time::UNIX_EPOCH
            + std::time::Duration::from_secs(
                layer2_core::seconds_from_rfc3339(&activity)
                    .unwrap()
                    .saturating_add(901)
                    .max(layer2_core::seconds_from_rfc3339("2026-11-14T01:00:00Z").unwrap()),
            ),
    );
    assert_eq!(
        store
            .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                expected_policy_revision: None,
                sandbox_id: parent.id.clone(),
                requested_at: requested_at.clone(),
                pause_after_seconds: 900,
                auto_pause_enabled: false,
                cause: Default::default(),
            })
            .await
            .unwrap(),
        sandbox::store::SandboxMaintenanceOutcome::Scheduled
    );
    // Activation deliberately ignores the historical always-keep-alive policy
    // and must still reach its retained aggregate's transactional fence.
    assert!(store
        .schedule_inactivity_pause(SandboxInactivityPauseRequest {
            expected_policy_revision: None,
            sandbox_id: parent.id,
            requested_at,
            pause_after_seconds: 900,
            auto_pause_enabled: true,
            cause: Default::default(),
        })
        .await
        .is_ok());
    let policy = db
        .collection::<Document>("sandbox_profiles")
        .find_one(doc! {"_id":seed.target.sandbox_profile.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(
        policy.get_i64("inactivity_fence").unwrap() >= 1,
        "maintenance must reach the retained Profile policy fence"
    );
    db.drop().await.unwrap();
}

async fn finish_declared_agent_startup(store: &MongoSandboxStore, parent: &layer2_core::SandboxId) {
    const MEMBER: &str = "fixture-manager";
    let store = Arc::new(
        store
            .clone()
            .enable_agent_ownership(MEMBER.into())
            .await
            .unwrap(),
    );
    let ownership = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let bucket = [layer2_core::sandbox_shard_id(parent.as_str())];
    let scope = WorkScope {
        member_instance_id: MEMBER,
        protocol: PROTOCOL_VERSION,
        buckets: &bucket,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let due = store
        .due_in(
            &scope,
            now,
            None,
            2,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    assert_eq!(due.candidates.len(), 1);
    let candidate = &due.candidates[0];
    assert_eq!(&candidate.sandbox_id, parent);
    let writes = store.scoped_agent_startup_writes().unwrap();
    let authority = ownership.acquire(&candidate.id).await.unwrap().unwrap();
    authority
        .run(async {
            let now = std::time::SystemTime::now();
            let claim = store
                .claim_in(&scope, candidate, now, None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            let effect_key = claim
                .lease
                .effect_keys(claim.agent.id.as_str())
                .supervisor_operation_key("open_agent_complete");
            let base_commit = claim.workspace.resolved_commit.clone().unwrap();
            let payload = OpenAgentCompletePayload {
                rt_op_id: effect_key.to_string(),
                resources: AgentResourcePlan {
                    agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
                    worktree: WorktreeTarget {
                        workspace: claim.workspace.name.clone(),
                        name: claim.worktree.name.clone(),
                    },
                    base: base_commit.clone(),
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
            writes
                .pin_fixture_startup_open(&claim, &payload)
                .await
                .unwrap();
            let proof = AgentStartupReady {
                agent_id: claim.agent.id.clone(),
                effect_key: effect_key.to_string(),
                open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
                authority_fence: claim.lease.op_fence,
                runtime_generation: claim
                    .agent
                    .conversation
                    .runtime_generation
                    .unwrap_or_default()
                    .checked_add(1)
                    .unwrap(),
                conversation_id: format!("declared-{}", claim.agent.id),
                worktree_path: claim.worktree.path.clone(),
                worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
                worktree_base_commit: base_commit,
            };
            assert_eq!(
                store
                    .publish_startup_ready(&claim, &proof, &layer2_core::rfc3339_at(now))
                    .await
                    .unwrap(),
                AgentStartupPublication::Committed,
            );
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn provisioning_personal_sandbox_finishes_declared_children_during_erasure() {
    continuation(false, false).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn provisioning_personal_sandbox_finishes_declared_children_after_erasure() {
    continuation(false, true).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn organization_owned_sandbox_finishes_declared_children_during_erasure() {
    continuation(true, false).await;
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn organization_owned_sandbox_finishes_declared_children_after_erasure() {
    continuation(true, true).await;
}
