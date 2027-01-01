use super::*;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{
    AgentAdmissionStore, AgentStore, WorkspaceAdmissionStore, WorkspaceStore,
};
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, SandboxCredentialSource, Workspace, WorkspaceOrigin,
    WorkspaceService, WorkspaceServiceError, WorkspaceStatus,
};
use layer2_core::WorkspaceId;
use layer3_adapter::owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION};

#[path = "phase_c_identity/claim_tests.rs"]
mod claim_tests;
#[path = "phase_c_identity/inline_admission.rs"]
mod inline_admission;
#[path = "phase_c_identity/snapshot.rs"]
mod snapshot;
#[path = "phase_c_identity/write_conflict.rs"]
mod write_conflict;
use snapshot::{assert_publication_events, PhaseCSnapshot};
use write_conflict::WriteConflict;

const INLINE_ORIGIN: &str = "inline-create-fixture";

#[derive(Clone, Copy, Debug)]
enum Occupancy {
    Empty,
    SameOrigin,
    Rollback,
    ExpiredClaim,
    ExpiredClaimRollback,
    RetriedClaimRollback,
    SameOriginThenRemove,
    InvalidSeed(SeedChange),
    HistoricalSlotZero,
    ForeignName,
    WrongOriginAtReservedId,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_publishes_the_early_slot_zero_reservation() {
    exercise(Occupancy::SameOrigin).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_rollback_settles_early_agent_and_its_first_command() {
    exercise(Occupancy::Rollback).await;
}

#[path = "phase_c_identity/rollback_tests.rs"]
mod rollback_tests;
use rollback_tests::assert_early_rollback;

#[derive(Clone, Copy, Debug)]
enum SeedChange {
    Missing,
    Blank,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_retains_the_predecessor_for_remove_workspace() {
    exercise(Occupancy::SameOriginThenRemove).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_refuses_missing_or_blank_cold_seeds() {
    for change in [SeedChange::Missing, SeedChange::Blank] {
        exercise(Occupancy::InvalidSeed(change)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_inline_admission_refuses_historical_wrong_id() {
    exercise(Occupancy::HistoricalSlotZero).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_refuses_a_foreign_workspace_at_the_live_name() {
    exercise(Occupancy::ForeignName).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_refuses_wrong_origin_at_the_reserved_id() {
    exercise(Occupancy::WrongOriginAtReservedId).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_phase_c_inserts_slot_zero_without_an_early_reservation() {
    exercise(Occupancy::Empty).await;
}

async fn exercise(occupancy: Occupancy) {
    exercise_with_write_conflict(occupancy, None).await;
}

async fn exercise_with_write_conflict(occupancy: Occupancy, fault: Option<WriteConflict>) {
    let (store, database) = create_store().await;
    let profiles = Arc::new(
        MongoProfileStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    let custody = store.create_credential_custody_fixture().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let mut sandbox = harness.create().await;
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: INLINE_ORIGIN.into(),
    };
    seed_cold_workspace_profiles(&profiles, &mut sandbox).await;
    sandbox.profile.content.workspace_profiles.truncate(1);
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    let reference = sandbox.profile.content.workspace_profiles[0].clone();
    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let material = ManagedSandboxCredentials::provided_material(
        &sandbox.id,
        &sandbox.owner,
        &sandbox.credential.effective_reaches(),
        &key,
    )
    .unwrap();
    sandbox.credential.source = material.source.clone();
    assert!(matches!(
        &sandbox.credential.source,
        SandboxCredentialSource::Provided { .. }
    ));
    let credential = material.authority.clone();
    custody.insert(material).await.unwrap();
    sandbox.work.execution = Some(custom_execution());
    let ctx = admit(&store, sandbox, &layer2_core::now_rfc3339()).await;
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
    let (parent, reserved_id, profile) = store
        .read_cold_create_workspace(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert!(parent.accepts_lifecycle_bootstrap(INLINE_ORIGIN));
    assert_eq!(reserved_id, ctx.keys().bootstrap_workspace_id(0));
    assert_eq!(profile.id, reference.id);
    assert_eq!(profile.revision, reference.revision);

    if let Occupancy::InvalidSeed(change) = occupancy {
        let service = WorkspaceService::new(Arc::new(store.clone()), profiles);
        assert_invalid_seed(
            &store, &database, &ctx, &service, &parent, &reference, change,
        )
        .await;
        database.drop().await.unwrap();
        return;
    }

    if matches!(occupancy, Occupancy::HistoricalSlotZero) {
        inline_admission::assert_historical_id_refused(
            &store, &database, &ctx, profiles, &parent, &reference, profile,
        )
        .await;
        database.drop().await.unwrap();
        return;
    }
    let mut early_agent = None;
    let incumbent = match occupancy {
        Occupancy::Empty => None,
        Occupancy::SameOrigin
        | Occupancy::SameOriginThenRemove
        | Occupancy::Rollback
        | Occupancy::ExpiredClaim
        | Occupancy::ExpiredClaimRollback
        | Occupancy::RetriedClaimRollback => {
            let service = WorkspaceService::new(Arc::new(store.clone()), profiles);
            let workspace = service
                .create_profile_workspace(&parent, &reference, 0)
                .await
                .expect("admit the inline profile Workspace while Create owns the Sandbox");
            assert_eq!(workspace.status, WorkspaceStatus::Preparing);
            assert_eq!(
                workspace.origin,
                WorkspaceOrigin::SandboxProfile { index: 0 }
            );
            assert_eq!(workspace.profile, profile);
            if matches!(
                occupancy,
                Occupancy::ExpiredClaim
                    | Occupancy::ExpiredClaimRollback
                    | Occupancy::RetriedClaimRollback
            ) {
                let rollback = !matches!(occupancy, Occupancy::ExpiredClaim);
                claim_tests::historical_claim(&store, &database, &workspace, rollback).await;
                if matches!(occupancy, Occupancy::RetriedClaimRollback) {
                    claim_tests::retry_rollback(&database, &workspace).await;
                }
                if rollback {
                    claim_tests::rollback(&store, &database, &harness, &ctx, &workspace).await;
                    database.drop().await.unwrap();
                    return;
                }
            }
            if matches!(occupancy, Occupancy::SameOrigin | Occupancy::Rollback) {
                let mut agent =
                    crate::store::agent_access_fixtures::admission(&workspace, "phase_c");
                agent.origin = AgentOrigin::Lifecycle {
                    operation_id: INLINE_ORIGIN.into(),
                };
                agent.creation_key = format!(
                    "lifecycle:{}",
                    layer2_core::profiles::content_digest(&agent.origin).unwrap()
                );
                agent.event_at = layer2_core::now_rfc3339();
                if matches!(occupancy, Occupancy::Rollback) {
                    agent.created_by = Some(layer2_core::resource_access::ResourceActor::Human {
                        subject: agent.owner.clone(),
                    });
                    agent.first_message = Some(
                        layer2_core::sandbox::FirstMessageRecord::new(
                            agent.creation_key.clone(),
                            "Synthetic initial input",
                            agent.event_at.clone(),
                        )
                        .unwrap(),
                    );
                }
                let agent_id = agent.agent_id.clone();
                store.admit_agent(agent).await.unwrap();
                let agent = store.get_agent(&agent_id).await.unwrap().unwrap();
                assert_eq!(agent.workspace_id, workspace.id);
                assert_eq!(agent.status, AgentStatus::Starting);
                if matches!(occupancy, Occupancy::Rollback) {
                    assert_early_rollback(&store, &database, &harness, &ctx, agent).await;
                    database.drop().await.unwrap();
                    return;
                }
                early_agent = Some(agent);
            }
            Some(workspace)
        }
        Occupancy::ForeignName | Occupancy::WrongOriginAtReservedId => {
            // Seed occupied slots directly so the Phase C transaction has to
            // distinguish these rows independently of catalogue admission.
            let mut workspace = crate::store::agent_access_fixtures::workspace(&parent, "phase-c");
            workspace.profile = profile.clone();
            workspace.name = profile.content.workspace_name().unwrap();
            workspace.path = format!("/home/cma/{}", workspace.name);
            if matches!(occupancy, Occupancy::WrongOriginAtReservedId) {
                workspace.id = reserved_id.clone();
                workspace.origin = WorkspaceOrigin::Lifecycle {
                    operation_id: "foreign-inline-create".into(),
                };
                workspace.status = WorkspaceStatus::Preparing;
                workspace.resolved_commit = None;
                workspace.ready_at = None;
            } else {
                workspace.id = WorkspaceId::generate();
            }
            store.create_workspace(workspace.clone()).await.unwrap();
            assert_eq!(
                store.get_workspace(&workspace.id).await.unwrap(),
                Some(workspace.clone())
            );
            Some(workspace)
        }
        Occupancy::InvalidSeed(_) | Occupancy::HistoricalSlotZero => {
            unreachable!("admission refusals are checked before Bootstrap")
        }
    };

    assert_eq!(
        store
            .core()
            .begin_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        cma_core_store::guarded::TransitionOutcome::Applied
    );
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let home = fixture_home(&ctx.sandbox_id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                revision,
                &parent,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        cma_core_store::guarded::TransitionOutcome::Applied
    );
    let mut spec = CodexSandboxSpec::default();
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    spec.deployment.image.uri.clone_from(&image);
    let adapter = Arc::new(
        CodexAdapter::with_backend(harness.backend.clone(), spec)
            .with_home_volumes(Arc::new(InstallationHome(attachment))),
    );
    let worker = harness.worker_with_runtime_image(&ctx.lease.owner_member, adapter, &image);
    harness.backend.record_credential_requests();
    let receipt = worker
        .execute_cold_create_in_fixture_scope(&store, None, &custody, &ctx)
        .await
        .expect("owner-qualified Bootstrap must finish before testing Phase C");
    let requests = harness.backend.bootstrap_requests();
    let [(runtime, request)] = requests.as_slice() else {
        panic!("expected exactly one Bootstrap at Phase C");
    };
    assert_eq!(
        runtime.0,
        receipt.parent.runtime.as_ref().unwrap().runtime_id
    );
    assert_eq!(
        request.request.default_workspace.workspace_id,
        reserved_id.as_str()
    );
    assert_eq!(request.authority_fence, ctx.lease.op_fence);
    assert_eq!(receipt.credential, credential);
    let provenance = request.provenance.as_ref().unwrap();
    assert_eq!(provenance.originating_fence, ctx.lease.originating_fence());
    assert_eq!(
        harness.backend.bootstrap_sandbox_owners(),
        [SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: provenance.runtime.clone(),
            instance_id: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        }]
    );
    let now = layer2_core::now_rfc3339();
    let ready = receipt.ready_workspace(&now).unwrap();
    let ctx = match fault {
        Some(fault) => fault.enter(&database, &ctx).await,
        None => ctx,
    };
    let before = PhaseCSnapshot::read(&store, &database, &ctx).await;
    assert_eq!(before.parent.get_str("status").unwrap(), "provisioning");
    assert!(!before.parent.contains_key("op_terminal_result"));
    assert_eq!(before.workspaces.len(), usize::from(incumbent.is_some()));
    let result = match fault {
        Some(fault) => Box::pin(fault.publish(&database, &ctx, receipt, &now)).await,
        None => Box::pin(store.commit_cold_create(&ctx, &custody, receipt, &now)).await,
    };
    let after = PhaseCSnapshot::read(&store, &database, &ctx).await;
    if let Some(fault @ (WriteConflict::ExhaustBudget | WriteConflict::Expired)) = fault {
        if fault == WriteConflict::Expired {
            assert_eq!(result, Ok(Confirmed::Superseded), "lapsed custody");
        } else {
            assert!(
                matches!(result, Err(SandboxStoreError::Unavailable(_))),
                "{result:?}"
            );
        }
        assert_eq!(
            after, before,
            "a refused retry must leave Phase C unpublished"
        );
        database.drop().await.unwrap();
        return;
    }
    match occupancy {
        Occupancy::Rollback | Occupancy::ExpiredClaimRollback | Occupancy::RetriedClaimRollback => {
            unreachable!()
        }
        Occupancy::Empty
        | Occupancy::SameOrigin
        | Occupancy::SameOriginThenRemove
        | Occupancy::ExpiredClaim => {
            let incumbent_id = incumbent.as_ref().map(|row| &row.id);
            assert_eq!(
                result,
                Ok(Confirmed::Applied(())),
                "Phase C for {occupancy:?}, incumbent {incumbent_id:?}, Bootstrap ID {reserved_id}"
            );
            if let Some(incumbent_id) = incumbent_id {
                assert_eq!(
                    incumbent_id, &reserved_id,
                    "early admission must return the cold seed ID"
                );
            }
            assert_eq!(after.parent.get_str("status").unwrap(), "active");
            assert_eq!(
                after
                    .parent
                    .get_document("record")
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "active"
            );
            assert_eq!(
                after
                    .parent
                    .get_document("op_terminal_result")
                    .unwrap()
                    .get_i64("op_fence")
                    .unwrap(),
                i64::try_from(ctx.lease.op_fence).unwrap()
            );
            assert!(store
                .get_sandbox(&ctx.sandbox_id)
                .await
                .unwrap()
                .unwrap()
                .in_flight_operation()
                .is_none());
            let [workspace] = after.workspaces.as_slice() else {
                panic!("Phase C must publish exactly one Workspace");
            };
            assert_eq!(workspace.get_str("_id").unwrap(), reserved_id.as_str());
            let stored = store.get_workspace(&reserved_id).await.unwrap().unwrap();
            assert_eq!(stored.status, WorkspaceStatus::Ready);
            assert_eq!(stored.origin, WorkspaceOrigin::SandboxProfile { index: 0 });
            assert_eq!(stored.profile, ready.profile);
            assert_eq!(stored.resolved_commit, ready.resolved_commit);
            assert_eq!(stored.path, ready.path);
            assert_publication_events(&after.events, &reserved_id);
            assert!(!workspace.get_bool("work_pending").unwrap());
            assert!(stored.work_is_settled());
            if let Some(incumbent) = incumbent {
                let prior = &before.workspaces[0];
                let allocator = prior.get_i64("next_worktree_number").unwrap();
                if early_agent.is_some() {
                    assert!(allocator > i64::try_from(incumbent.next_worktree_number).unwrap());
                }
                assert_eq!(
                    workspace.get_i64("next_worktree_number").unwrap(),
                    allocator
                );
                let initial_lease = prior.get_document("op_lease").unwrap();
                assert_eq!(workspace.get_document("op_lease").unwrap(), initial_lease);
                assert!(!workspace.contains_key("workspace_operation_claim"));
                if matches!(
                    occupancy,
                    Occupancy::SameOriginThenRemove | Occupancy::ExpiredClaim
                ) {
                    assert_next_remove_fence(&store, &database, &stored, initial_lease, &now).await;
                }
            }
            if let Some(agent) = early_agent {
                assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
            }
        }
        Occupancy::ForeignName | Occupancy::WrongOriginAtReservedId => {
            assert_eq!(
                after, before,
                "refusal must preserve parent and Workspace BSON and events"
            );
            let conflict = match occupancy {
                Occupancy::ForeignName => SandboxStoreError::WorkspaceNameConflict,
                _ => SandboxStoreError::WorkspaceOriginConflict,
            };
            assert!(
                matches!(&result, Err(error) if error == &conflict || error == &SandboxStoreError::Conflict),
                "Phase C must classify {occupancy:?} as an identity conflict, got {result:?}"
            );
        }
        Occupancy::InvalidSeed(_) | Occupancy::HistoricalSlotZero => {
            unreachable!("admission refusals are checked before Bootstrap")
        }
    }
    database.drop().await.unwrap();
}

async fn assert_invalid_seed(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    ctx: &OperationContext,
    service: &WorkspaceService,
    parent: &Sandbox,
    reference: &WorkspaceProfileRef,
    change: SeedChange,
) {
    let update = match change {
        SeedChange::Missing => doc! {"$unset": {"op_create_workspace": ""}},
        SeedChange::Blank => doc! {"$set": {"op_create_workspace.id": "  "}},
    };
    let result = database
        .collection::<Document>("sandboxes")
        .update_one(doc! {"_id": ctx.sandbox_id.as_str()}, update)
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let before = PhaseCSnapshot::read(store, database, ctx).await;
    assert!(before.workspaces.is_empty());
    let reservation = service.create_profile_workspace(parent, reference, 0).await;
    let read = store.read_cold_create_workspace(ctx).await;
    assert_eq!(PhaseCSnapshot::read(store, database, ctx).await, before);
    assert!(
        matches!(reservation, Err(WorkspaceServiceError::Corrupt(_))),
        "{change:?} must be refused by catalogue admission"
    );
    assert!(
        matches!(read, Err(SandboxStoreError::Corrupt(_))),
        "{change:?} must be refused by the Phase B seed reader"
    );
}

async fn assert_next_remove_fence(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    workspace: &Workspace,
    initial_lease: &Document,
    at: &str,
) {
    let removal = store
        .begin_workspace_removal(&workspace.id, &workspace.owner, at.into())
        .await
        .unwrap();
    assert_eq!(removal.status, WorkspaceStatus::Removing);
    let row = database
        .collection::<Document>("workspaces")
        .find_one(doc! {"_id": workspace.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let next = row.get_document("op_lease").unwrap();
    assert_eq!(next.get_str("op_kind").unwrap(), "remove_workspace");
    assert_eq!(
        next.get_i64("op_fence").unwrap(),
        initial_lease.get_i64("op_fence").unwrap() + 1
    );
}
