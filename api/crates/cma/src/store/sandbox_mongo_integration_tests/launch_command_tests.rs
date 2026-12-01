use super::*;
use layer2_core::sandbox::store::{
    SandboxLaunchCommand, SandboxLaunchCommandDisposition, SandboxLaunchCommandResult,
    SandboxLaunchCommandStore,
};
use layer2_core::sandbox::{SandboxCheckpointRef, SandboxLifecycleOperation, SandboxReviveCause};
use layer3_adapter::{CheckpointReceipt, WriterState};

mod grant_repair {
    use super::*;
    use layer2_core::sandbox::binding::ProvidedCredential;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::SandboxCredentialSource;
    use std::sync::Arc;

    mod fixtures {
        use super::*;
        use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin};
        use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
        use layer2_core::sandbox::lifecycle::ActiveOpLease;
        use layer2_core::sandbox::{
            ProvisioningExecution, RuntimeBinding, SandboxCredentialSource,
        };

        const BOUND_AT: &str = "2026-09-05T00:00:30Z";

        pub(super) async fn sandbox_row(store: &MongoSandboxStore, sandbox: &Sandbox) -> Document {
            store
                .sandboxes
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .await
                .unwrap()
                .unwrap()
        }

        pub(super) async fn install_workspace_profiles(
            client: &Client,
            database: &str,
            include_additional: bool,
        ) -> Vec<WorkspaceProfileSnapshot> {
            let store = MongoProfileStore::open(client, database).await.unwrap();
            let mut profiles = Vec::new();
            for name in ["default-project", "additional-project"]
                .into_iter()
                .take(if include_additional { 2 } else { 1 })
            {
                let profile = WorkspaceProfile {
                    internal: false,
                    id: WorkspaceProfileId(format!("wkp_{name}")),
                    owner: SubjectId::new("owner"),
                    name: name.into(),
                    description: String::new(),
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
                };
                let id = profile.id.clone();
                store.create_workspace_profile(profile).await.unwrap();
                let revision = store
                    .publish_workspace_profile(&id, 1, NOW.into())
                    .await
                    .unwrap();
                profiles.push(WorkspaceProfileSnapshot::from(&revision));
            }
            profiles
        }

        pub(super) fn additional_workspace_pin(
            sandbox: &Sandbox,
            lease: &ActiveOpLease,
            profile: &WorkspaceProfileSnapshot,
        ) -> Document {
            let key = lease
                .effect_keys(sandbox.id.as_str())
                .supervisor_operation_key("profile-workspace-1");
            doc! {
                "index": 1_i32,
                "id": format!("wks_{key}"),
                "profile": mongodb::bson::serialize_to_document(profile).unwrap(),
            }
        }

        pub(super) async fn assert_refuses_occupied_default(
            store: &MongoSandboxStore,
            failed: &Sandbox,
            default: &Workspace,
        ) {
            store.create_workspace(default.clone()).await.unwrap();
            let before = sandbox_row(store, failed).await;
            let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
            assert_eq!(
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id.clone(),
                        failed.owner.clone(),
                        "launch-atomic".into(),
                        MINUTE.into(),
                    ))
                    .await,
                Err(SandboxStoreError::Conflict),
            );
            assert_eq!(sandbox_row(store, failed).await, before);
            assert_eq!(
                store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
                events
            );
            assert_eq!(
                store.get_workspace(&default.id).await.unwrap().as_ref(),
                Some(default)
            );
            let removed = store
                .workspaces
                .delete_one(doc! { "_id": default.id.as_str() })
                .await
                .unwrap();
            assert_eq!(removed.deleted_count, 1);
        }

        pub(super) async fn credential_debt(
            store: &MongoSandboxStore,
            sandbox: &Sandbox,
            lease: &ActiveOpLease,
        ) -> Option<Document> {
            let debt_id = lease
                .effect_keys(sandbox.id.as_str())
                .compensation_debt_key(layer2_core::CompensationDebtKind::CredentialRevoke);
            store
                .client
                .database(&store.sandboxes.namespace().db)
                .collection::<Document>("outbox_debts")
                .find_one(
                    doc! { "_id": debt_id, "owner_id": sandbox.owner.as_str(), "op_id": &lease.op_id },
                )
                .await
                .unwrap()
        }

        async fn seed_numbered_predecessor(
            store: &MongoSandboxStore,
            id: &SandboxId,
        ) -> Option<Document> {
            let sandbox = store.get_sandbox(id).await.unwrap().unwrap();
            let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
            let lease = ActiveOpLease::successor(
                sandbox.operation_lease(),
                format!("create:{id}"),
                MajorOpKind::ProvisionSandbox,
                "launch-fixture-am".into(),
                now_ms,
            )
            .unwrap();
            let mut session = store.client.start_session().await.unwrap();
            crate::store::sandbox_mongo::start_transaction(&mut session)
                .await
                .unwrap();
            let write = store
                .sandboxes
                .update_one(
                    doc! { "_id": id.as_str(), "status": "provisioning" },
                    doc! { "$set": {
                        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
                        "owner_epoch": 7_i64,
                    }},
                )
                .session(&mut session)
                .await
                .unwrap();
            assert_eq!(write.matched_count, 1);
            if !sandbox.credential.source.is_managed() {
                session.commit_transaction().await.unwrap();
                return None;
            }
            let origin = Origin {
                resource: DebtResource::Sandbox(id.clone()),
                sandbox_id: id.clone(),
                owner_id: sandbox.owner.clone(),
                op_id: lease.op_id.clone(),
                op_fence: lease.originating_fence(),
                write_fence: lease.op_fence,
            };
            store
                .outbox_debts()
                .put_guard(
                    &mut session,
                    &origin,
                    &lease.effect_keys(id.as_str()).credential_issuance_key(),
                    now_ms,
                )
                .await
                .unwrap();
            session.commit_transaction().await.unwrap();
            credential_debt(store, &sandbox, &lease).await
        }

        pub(super) async fn assert_refuses_missing_epoch(
            store: &MongoSandboxStore,
            failed: &Sandbox,
        ) {
            assert!(failed.operation_lease().is_some());
            let filter = doc! { "_id": failed.id.as_str(), "status": "failed" };
            let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
            for update in [
                doc! { "$unset": { "owner_epoch": "" } },
                doc! { "$set": { "owner_epoch": Bson::Null } },
            ] {
                let write = store
                    .sandboxes
                    .update_one(filter.clone(), update)
                    .await
                    .unwrap();
                assert_eq!(write.matched_count, 1);
                let before = sandbox_row(store, failed).await;
                let result = store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id.clone(),
                        failed.owner.clone(),
                        "launch-atomic".into(),
                        MINUTE.into(),
                    ))
                    .await;
                assert!(
                    matches!(result, Err(SandboxStoreError::Corrupt(message)) if message == "invalid Sandbox receiver epoch")
                );
                assert_eq!(sandbox_row(store, failed).await, before);
                assert_eq!(
                    store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
                    events
                );
            }
            let restored = store
                .sandboxes
                .update_one(filter, doc! { "$set": { "owner_epoch": 7_i64 } })
                .await
                .unwrap();
            assert_eq!(restored.matched_count, 1);
        }

        pub(super) async fn assert_repair_rolls_back_when_event_is_rejected(
            store: &MongoSandboxStore,
            failed: &Sandbox,
        ) {
            let db = store.client.database(&store.sandbox_events.namespace().db);
            let debts = db.collection::<Document>("outbox_debts");
            let debt_filter = doc! { "sandbox_id": failed.id.as_str() };
            let before = sandbox_row(store, failed).await;
            let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
            let debt_count = debts.count_documents(debt_filter.clone()).await.unwrap();
            db.run_command(doc! {
                "collMod": store.sandbox_events.name(),
                "validator": { "seq": { "$ne": 2_i64 } },
                "validationLevel": "strict",
                "validationAction": "error",
            })
            .await
            .unwrap();
            let result = store
                .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                    failed.id.clone(),
                    failed.owner.clone(),
                    "launch-atomic".into(),
                    MINUTE.into(),
                ))
                .await;
            db.run_command(doc! { "collMod": store.sandbox_events.name(), "validator": {} })
                .await
                .unwrap();
            assert!(matches!(result, Err(SandboxStoreError::Unavailable(detail))
                if detail.contains("Document failed validation")));
            assert_eq!(sandbox_row(store, failed).await, before);
            assert_eq!(
                store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
                events
            );
            assert_eq!(
                debts.count_documents(debt_filter).await.unwrap(),
                debt_count
            );
        }

        pub(super) async fn admit_failed(
            store: &MongoSandboxStore,
            suffix: &str,
            launch_id: &str,
            scoped_home: bool,
        ) -> Sandbox {
            fail_launch(
                store,
                suffix,
                launch_id,
                scoped_home,
                SandboxCredentialSource::Managed,
                false,
                &[],
            )
            .await
            .0
        }

        pub(super) async fn fail_launch(
            store: &MongoSandboxStore,
            suffix: &str,
            launch_id: &str,
            scoped_home: bool,
            credential_source: SandboxCredentialSource,
            numbered_predecessor: bool,
            workspace_profiles: &[WorkspaceProfileSnapshot],
        ) -> (Sandbox, Option<Document>) {
            let mut fresh = fresh_launch_sandbox(suffix, launch_id);
            fresh.credential.source = credential_source;
            fresh.profile.content.workspace_profiles = workspace_profiles
                .iter()
                .map(|profile| WorkspaceProfileRef::new(profile.id.clone(), profile.revision))
                .collect();
            fresh.profile.digest =
                layer2_core::profiles::content_digest(&fresh.profile.content).unwrap();
            let id = fresh.id.clone();
            seed_launch(store, &fresh).await;
            let predecessor_guard = if numbered_predecessor {
                seed_numbered_predecessor(store, &id).await
            } else {
                None
            };
            let mut failed = store.get_sandbox(&id).await.unwrap().unwrap();
            failed.status = SandboxStatus::Failed;
            failed.failure = Some(TypedFailure {
                class: "service_not_granted".into(),
                detail: "github".into(),
            });
            failed.runtime = Some(RuntimeBinding {
                boot_id: None,
                runtime_id: format!("runtime-{suffix}"),
                runtime_version: "image-v1".into(),
                provision_generation: Some(1),
                bound_at: BOUND_AT.into(),
            });
            failed.lifecycle.runtime_generation_high_water = 1;
            failed.work = SandboxWorkState::settled(MINUTE.into());
            if scoped_home {
                let home = native_home(&failed.id);
                let pool = &home.native_pool.as_ref().unwrap().request.pool;
                let runtime = failed.runtime.as_mut().unwrap();
                runtime.boot_id = Some("a".repeat(32));
                runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
                runtime.runtime_version.clone_from(&pool.spec.image.uri);
                failed.lifecycle.home = Some(Box::new(home));
                failed.work.execution = Some(ProvisioningExecution::default());
            }
            failed.updated_at = MINUTE.into();
            failed.revision = 2;
            store.save_sandbox(1, failed.clone()).await.unwrap();
            (failed, predecessor_guard)
        }
    }
    mod lineage {
        use super::{fixtures::admit_failed, *};

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn launch_repair_requires_original_workspace_lineage_from_a_later_lease() {
            let (client, name) = database("launch_repair_lineage").await;
            let store = MongoSandboxStore::open(&client, &name).await.unwrap();
            store.install_sandbox_admission_routing_fixture().unwrap();
            let profiles = install_workspace_profiles(&client, &name, false).await;
            let launch_id = "launch-lineage";
            let (failed, _) = fail_launch(
                &store,
                "lineage",
                launch_id,
                true,
                SandboxCredentialSource::Managed,
                true,
                &profiles,
            )
            .await;
            let command = || {
                SandboxLaunchCommand::repair_service_grant(
                    failed.id.clone(),
                    failed.owner.clone(),
                    launch_id.into(),
                    MINUTE.into(),
                )
            };
            let original = failed.operation_lease().unwrap();
            let SandboxLaunchCommandResult::Accepted(first) = store
                .schedule_sandbox_launch_command(command())
                .await
                .unwrap()
            else {
                panic!("the original cold lease qualifies the missing Workspace pin");
            };
            let first_row = sandbox_row(&store, &failed).await;
            let pin = first_row.get_document(WORKSPACE_PIN).unwrap();
            let lineage = first_row.get_document(WORKSPACE_LINEAGE).unwrap();
            let original_id = format!(
                "wks_{}",
                original
                    .effect_keys(failed.id.as_str())
                    .supervisor_operation_key("default-workspace")
            );
            assert_eq!(pin.get_str("id").unwrap(), original_id);
            let later = first.sandbox.operation_lease().unwrap();
            assert_ne!(later.op_id, original.op_id);

            // Seed a retained Failed row after a later repair, preserving its lease.
            let mut failed_later = first.sandbox.clone();
            failed_later.status = SandboxStatus::Failed;
            failed_later.failure.clone_from(&failed.failure);
            failed_later.revision += 1;
            let fields =
                crate::store::sandboxes::sandbox_replacement_fields(&failed_later).unwrap();
            let update = store
                .sandboxes
                .update_one(
                    doc! { "_id": failed.id.as_str(), "status": "provisioning" },
                    doc! {
                        "$set": fields,
                        "$unset": { WORKSPACE_PIN: "", WORKSPACE_LINEAGE: "" },
                    },
                )
                .await
                .unwrap();
            assert_eq!(update.modified_count, 1);
            let before = sandbox_row(&store, &failed).await;
            let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
            assert_eq!(
                store.schedule_sandbox_launch_command(command()).await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(sandbox_row(&store, &failed).await, before);
            assert_eq!(
                store.sandbox_events(&failed.id, 0, 20).await.unwrap(),
                events
            );

            let restored = store
                .sandboxes
                .update_one(
                    doc! { "_id": failed.id.as_str(), "status": "failed" },
                    doc! { "$set": { WORKSPACE_LINEAGE: lineage } },
                )
                .await
                .unwrap();
            assert_eq!(restored.modified_count, 1);
            let SandboxLaunchCommandResult::Accepted(next) = store
                .schedule_sandbox_launch_command(command())
                .await
                .unwrap()
            else {
                panic!("the retained original lineage qualifies the later repair");
            };
            let next_lease = next.sandbox.operation_lease().unwrap();
            assert_eq!(next_lease.op_fence, later.op_fence + 1);
            let row = sandbox_row(&store, &failed).await;
            assert_eq!(row.get_document(WORKSPACE_PIN).unwrap(), pin);
            assert_eq!(row.get_document(WORKSPACE_LINEAGE).unwrap(), lineage);
            assert_eq!(
                store.sandbox_events(&failed.id, 0, 20).await.unwrap().len(),
                events.len() + 1
            );
            client.database(&name).drop().await.unwrap();
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
        async fn repair_rejections_do_not_mutate_state_or_append_events() {
            let (client, name) = database("launch_repair_reject").await;
            let store = MongoSandboxStore::open(&client, &name).await.unwrap();
            store.install_sandbox_admission_routing_fixture().unwrap();
            let failed = admit_failed(&store, "reject", "launch-reject", false).await;
            let events = store.sandbox_events(&failed.id, 0, 10).await.unwrap();

            assert_eq!(
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id.clone(),
                        SubjectId::new("other"),
                        "launch-reject".into(),
                        MINUTE.into(),
                    ))
                    .await,
                Err(SandboxStoreError::NotFound)
            );
            assert_eq!(
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id.clone(),
                        failed.owner.clone(),
                        "launch-wrong".into(),
                        MINUTE.into(),
                    ))
                    .await
                    .unwrap(),
                SandboxLaunchCommandResult::OriginMismatch
            );

            assert_eq!(
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id.clone(),
                        failed.owner.clone(),
                        "launch-reject".into(),
                        MINUTE.into(),
                    ))
                    .await
                    .unwrap(),
                SandboxLaunchCommandResult::NotEligible(failed.clone())
            );
            let invalid = admit_failed(&store, "state", "launch-state", true).await;
            let mut wrong_state = invalid.clone();
            wrong_state.failure.as_mut().unwrap().detail = "calendar".into();
            wrong_state.revision += 1;
            store
                .save_sandbox(invalid.revision, wrong_state.clone())
                .await
                .unwrap();
            assert_eq!(
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        wrong_state.id.clone(),
                        wrong_state.owner.clone(),
                        "launch-state".into(),
                        MINUTE.into(),
                    ))
                    .await
                    .unwrap(),
                SandboxLaunchCommandResult::NotEligible(wrong_state.clone())
            );

            assert_eq!(
                store.get_sandbox(&failed.id).await.unwrap(),
                Some(failed.clone())
            );
            assert_eq!(
                store.sandbox_events(&failed.id, 0, 10).await.unwrap(),
                events
            );
            assert_eq!(
                store.get_sandbox(&wrong_state.id).await.unwrap(),
                Some(wrong_state)
            );
            assert_eq!(
                store
                    .sandbox_events(&invalid.id, 0, 10)
                    .await
                    .unwrap()
                    .len(),
                1
            );
            let unpinned = admit_failed(
                &store,
                "missing-workspace",
                "launch-missing-workspace",
                true,
            )
            .await;
            let before = sandbox_row(&store, &unpinned).await;
            assert!(!before.contains_key(WORKSPACE_PIN));
            let events = store.sandbox_events(&unpinned.id, 0, 10).await.unwrap();
            for with_requested_workspace in [false, true] {
                if with_requested_workspace {
                    let mut requested = workspace(&unpinned, "wks_unproven_default", "requested");
                    requested.origin = WorkspaceOrigin::Trigger {
                        launch_id: "launch-missing-workspace".into(),
                    };
                    requested.profile.digest =
                        layer2_core::profiles::content_digest(&requested.profile.content).unwrap();
                    store.create_workspace(requested).await.unwrap();
                }
                assert_eq!(
                    store
                        .schedule_sandbox_launch_command(
                            SandboxLaunchCommand::repair_service_grant(
                                unpinned.id.clone(),
                                unpinned.owner.clone(),
                                "launch-missing-workspace".into(),
                                MINUTE.into(),
                            )
                        )
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
                assert_eq!(sandbox_row(&store, &unpinned).await, before);
                assert_eq!(
                    store.sandbox_events(&unpinned.id, 0, 10).await.unwrap(),
                    events
                );
            }
            client.database(&name).drop().await.unwrap();
        }
    }
    mod publication {
        use super::*;
        use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
        use crate::store::MongoSandboxCredentialStore;

        pub(super) async fn retain_supplied_credential(
            store: &MongoSandboxStore,
            parent: &Sandbox,
            key: &ProvidedCredential,
        ) -> (MongoSandboxCredentialStore, SandboxCredentialAuthority) {
            let custody = store.create_credential_custody_fixture().await;
            let material = ManagedSandboxCredentials::provided_material(
                &parent.id,
                &parent.owner,
                &parent.credential.reaches,
                key,
            )
            .unwrap();
            let authority = material.authority.clone();
            custody.insert(material).await.unwrap();
            (custody, authority)
        }

        pub(super) async fn assert_repaired_launch_publication(
            store: &MongoSandboxStore,
            ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
            custody: &MongoSandboxCredentialStore,
            authority: &SandboxCredentialAuthority,
            requested: &Workspace,
            additional_id: &WorkspaceId,
            additional_profile: &WorkspaceProfileSnapshot,
        ) {
            use crate::sandbox::worker::fenced_timeout::Confirmed;
            use crate::sandbox::worker::native_create::ColdCreateReceipt;
            use layer3_adapter::wire::v4::{
                BootstrapRuntimeReceipt, BootstrapRuntimeResponse, PublishedWorkspace,
            };

            let (parent, default_id, default_profile) = store
                .read_cold_create_workspace(ctx)
                .await
                .unwrap()
                .unwrap();
            let name = default_profile.content.workspace_name().unwrap();
            let commit = "b".repeat(40);
            let bootstrap = BootstrapRuntimeResponse::new(
                ctx.lease.op_fence,
                BootstrapRuntimeReceipt {
                    rt_op_id: ctx.keys().supervisor_operation_key("bootstrap").to_string(),
                    default_workspace: PublishedWorkspace {
                        workspace_id: default_id.to_string(),
                        path: format!("/home/cma/{name}"),
                        name,
                        resolved_commit: commit.clone(),
                        source_commit: None,
                    },
                    install_commands: vec![],
                },
            );
            let receipt = || {
                ColdCreateReceipt::launch_repair_fixture(
                    parent.clone(),
                    authority.clone(),
                    bootstrap.clone(),
                    (default_id.clone(), default_profile.clone()),
                )
            };
            assert_eq!(
                store
                    .commit_cold_create(ctx, custody, receipt(), &layer2_core::now_rfc3339())
                    .await
                    .unwrap(),
                Confirmed::Applied(()),
            );
            let active = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            assert_eq!(active.status, SandboxStatus::Active);
            assert_eq!(active.runtime, parent.runtime);
            assert_eq!(active.lifecycle.home, parent.lifecycle.home);
            assert_eq!(active.credential.current.as_ref(), Some(authority));
            assert_eq!(active.operation_lease(), Some(&ctx.lease));

            let ready = store.get_workspace(&default_id).await.unwrap().unwrap();
            assert_eq!(ready.status, WorkspaceStatus::Ready);
            assert_eq!(ready.origin, WorkspaceOrigin::SandboxProfile { index: 0 });
            assert_eq!(ready.profile, default_profile);
            assert_eq!(ready.resolved_commit.as_deref(), Some(commit.as_str()));
            let pending = store.get_workspace(additional_id).await.unwrap().unwrap();
            assert_eq!(pending.status, WorkspaceStatus::Preparing);
            assert_eq!(pending.origin, WorkspaceOrigin::SandboxProfile { index: 1 });
            assert_eq!(&pending.profile, additional_profile);
            let row = store
                .workspaces
                .find_one(doc! { "_id": additional_id.as_str() })
                .await
                .unwrap()
                .unwrap();
            let lease = row.get_document("op_lease").unwrap();
            assert_eq!(lease.get_str("op_kind").unwrap(), "create_workspace");
            assert_eq!(
                lease.get_str("op_id").unwrap(),
                format!("workspace:{additional_id}:create")
            );
            let filter = doc! { "sandbox_id": parent.id.as_str() };
            assert_eq!(
                store
                    .workspaces
                    .count_documents(filter.clone())
                    .await
                    .unwrap(),
                3
            );
            let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
            assert!(matches!(
                events.last().map(|event| &event.kind),
                Some(SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active
                })
            ));

            let fresh = MongoSandboxStore::open(&store.client, &store.sandboxes.namespace().db)
                .await
                .unwrap();
            let fresh_custody = fresh.create_credential_custody_fixture().await;
            let later = layer2_core::rfc3339_at(
                std::time::SystemTime::now() + std::time::Duration::from_secs(1),
            );
            assert_eq!(
                fresh
                    .commit_cold_create(ctx, &fresh_custody, receipt(), &later)
                    .await
                    .unwrap(),
                Confirmed::Replayed(()),
            );
            let SandboxLaunchCommandResult::Accepted(replayed) = fresh
                .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                    parent.id.clone(),
                    parent.owner.clone(),
                    "launch-atomic".into(),
                    later,
                ))
                .await
                .unwrap()
            else {
                panic!("fresh Launch retry must read the Active outcome");
            };
            assert_eq!(
                replayed.disposition,
                SandboxLaunchCommandDisposition::AlreadySatisfied
            );
            assert_eq!(replayed.sandbox, active);
            assert_eq!(fresh.get_workspace(&default_id).await.unwrap(), Some(ready));
            assert_eq!(
                fresh.get_workspace(additional_id).await.unwrap(),
                Some(pending)
            );
            assert_eq!(
                fresh.get_workspace(&requested.id).await.unwrap().as_ref(),
                Some(requested)
            );
            assert_eq!(fresh.workspaces.count_documents(filter).await.unwrap(), 3);
            assert_eq!(
                fresh.sandbox_events(&parent.id, 0, 20).await.unwrap(),
                events
            );
        }
    }

    use fixtures::{
        additional_workspace_pin, assert_refuses_missing_epoch, assert_refuses_occupied_default,
        assert_repair_rolls_back_when_event_is_rejected, credential_debt, fail_launch,
        install_workspace_profiles, sandbox_row,
    };
    use publication::{assert_repaired_launch_publication, retain_supplied_credential};

    const WORKSPACE_PIN: &str = "op_create_workspace";
    const WORKSPACE_LINEAGE: &str = "op_create_workspace_lineage";
    const ADDITIONAL_WORKSPACE_PINS: &str = "op_create_additional_workspaces";

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn repair_is_atomic_concurrent_and_visible_to_normal_work_discovery() {
        check_concurrent_repair(true, None).await;
        check_concurrent_repair(false, None).await;
        let provided =
            ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
        check_concurrent_repair(true, Some(&provided)).await;
    }

    async fn check_concurrent_repair(
        numbered_predecessor: bool,
        provided: Option<&ProvidedCredential>,
    ) {
        let credential_source = provided.map_or(SandboxCredentialSource::Managed, |key| {
            SandboxCredentialSource::Provided {
                key_sha256: key.sha256(),
            }
        });
        let (client, name) = database("launch_repair").await;
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        store.install_sandbox_admission_routing_fixture().unwrap();
        let profiles = install_workspace_profiles(&client, &name, numbered_predecessor).await;
        let (failed, predecessor_guard) = fail_launch(
            &store,
            "atomic",
            "launch-atomic",
            true,
            credential_source,
            numbered_predecessor,
            &profiles,
        )
        .await;
        let mut requested = workspace(&failed, "wks_launch_requested", "requested-project");
        requested.origin = WorkspaceOrigin::Trigger {
            launch_id: "launch-atomic".into(),
        };
        requested.profile.digest =
            layer2_core::profiles::content_digest(&requested.profile.content).unwrap();
        store.create_workspace(requested.clone()).await.unwrap();
        let original_keys = failed.operation_lease().map_or_else(
            || {
                layer2_core::DeterministicKeyTree::new(
                    failed.id.as_str(),
                    format!("create:{}", failed.id),
                    1,
                )
            },
            |lease| lease.effect_keys(failed.id.as_str()),
        );
        let default_id = WorkspaceId(format!(
            "wks_{}",
            original_keys.supervisor_operation_key("default-workspace"),
        ));
        let mut default = workspace(&failed, default_id.as_str(), "default-project");
        default.profile = profiles[0].clone();
        let pin = doc! {
            "id": default.id.as_str(),
            "profile": mongodb::bson::serialize_to_document(&default.profile).unwrap(),
        };
        let mut seeds = doc! { WORKSPACE_PIN: &pin };
        if let [_, additional] = profiles.as_slice() {
            seeds.insert(
                ADDITIONAL_WORKSPACE_PINS,
                vec![additional_workspace_pin(
                    &failed,
                    failed.operation_lease().unwrap(),
                    additional,
                )],
            );
        }
        let result = store
            .sandboxes
            .update_one(
                doc! { "_id": failed.id.as_str(), "status": "failed" },
                doc! { "$set": seeds },
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        if numbered_predecessor {
            assert_refuses_missing_epoch(&store, &failed).await;
            assert_repair_rolls_back_when_event_is_rejected(&store, &failed).await;
            assert_refuses_occupied_default(&store, &failed, &default).await;
            let removed = store
                .sandboxes
                .update_one(
                    doc! { "_id": failed.id.as_str(), "status": "failed" },
                    doc! { "$unset": { WORKSPACE_PIN: "" } },
                )
                .await
                .unwrap();
            assert_eq!(removed.modified_count, 1);
        }

        let supplied = match provided {
            Some(key) => Some(retain_supplied_credential(&store, &failed, key).await),
            None => None,
        };
        let results = futures_util::future::join_all((0..16).map(|_| {
            let store = store.clone();
            let failed = failed.clone();
            async move {
                store
                    .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                        failed.id,
                        failed.owner,
                        "launch-atomic".into(),
                        MINUTE.into(),
                    ))
                    .await
            }
        }))
        .await;
        let mut scheduled = 0;
        let mut replayed = 0;
        let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
        let stored = replacement.get_sandbox(&failed.id).await.unwrap().unwrap();
        for result in results {
            let SandboxLaunchCommandResult::Accepted(outcome) = result.unwrap() else {
                panic!("eligible repair was refused");
            };
            assert_eq!(outcome.sandbox, stored);
            match outcome.disposition {
                SandboxLaunchCommandDisposition::Scheduled => scheduled += 1,
                SandboxLaunchCommandDisposition::AlreadyScheduled => replayed += 1,
                SandboxLaunchCommandDisposition::AlreadySatisfied => {
                    panic!("no worker activated this sandbox")
                }
            }
        }
        assert_eq!((scheduled, replayed), (1, 15));
        let row = sandbox_row(&replacement, &failed).await;
        assert_eq!(row.get_document(WORKSPACE_PIN).unwrap(), &pin);
        let lineage = row.get_document(WORKSPACE_LINEAGE).unwrap();
        assert_eq!(
            lineage.get_str("op_id").unwrap(),
            format!("create:{}", failed.id)
        );
        assert_eq!(lineage.get_i64("originating_fence").unwrap(), 1);
        assert_eq!(
            replacement.get_workspace(&requested.id).await.unwrap(),
            Some(requested.clone())
        );
        assert!(replacement
            .get_workspace(&default.id)
            .await
            .unwrap()
            .is_none());

        assert_eq!(stored.revision, failed.revision + 1);
        assert_eq!(stored.status, SandboxStatus::Provisioning);
        assert_eq!(stored.failure, None);
        assert_eq!(stored.origin, failed.origin);
        assert_eq!(stored.credential, failed.credential);
        assert_eq!(stored.runtime, failed.runtime);
        assert_eq!(stored.lifecycle.home, failed.lifecycle.home);
        assert_eq!(stored.work.execution, failed.work.execution);
        let lease = stored
            .in_flight_operation()
            .expect("repair must publish an active lease");
        assert_eq!(lease.op_kind, MajorOpKind::ProvisionSandbox);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        if let [_, additional] = profiles.as_slice() {
            assert_eq!(
                row.get_array(ADDITIONAL_WORKSPACE_PINS).unwrap().as_slice(),
                &[Bson::Document(additional_workspace_pin(
                    &stored, lease, additional
                ))],
            );
            assert_ne!(
                additional_workspace_pin(&stored, lease, additional),
                additional_workspace_pin(&failed, failed.operation_lease().unwrap(), additional),
            );
        }
        let predecessor = failed.operation_lease().map_or(0, |lease| lease.op_fence);
        assert_eq!(lease.op_fence, predecessor + 1);
        let admitted_at = lease.lease_until_ms
            - i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
        assert_eq!(
            lease.deadline_at_ms - admitted_at,
            i64::try_from(MajorOpKind::ProvisionSandbox.hard_deadline().as_millis()).unwrap()
        );
        let events = store.sandbox_events(&failed.id, 0, 20).await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!((events[0].seq, events[1].seq), (1, 2));
        assert_eq!(
            events[1].kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Failed,
                to: SandboxStatus::Provisioning,
            }
        );
        let shard = layer2_core::sandbox_shard_id(failed.id.as_str());
        let view = store
            .sandbox_admission_routing()
            .unwrap()
            .snapshot(tokio::time::Instant::now())
            .unwrap();
        let scope = view.work_scope().unwrap();
        assert_eq!(lease.owner_member, scope.member_instance_id);
        assert!(scope.buckets.contains(&shard));
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let due = replacement
            .due_sandbox_operations(&scope, now_ms, None, 10)
            .await
            .unwrap();
        let [candidate] = due.candidates.as_slice() else {
            panic!("the admitted Launch repair must be visible in its member bucket");
        };
        assert!(scope.accepts(candidate));
        assert_eq!(candidate.id, failed.id);
        assert!(due.next.is_none());
        let observed = replacement
            .read_admitted_sandbox_operation(&failed.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&observed.lease, lease);
        assert_eq!(
            observed.owner_epoch,
            if numbered_predecessor { 8 } else { 1 }
        );
        assert_eq!(observed.runtime_generation, 1);
        assert_eq!(observed.attempt, 0);
        assert_eq!(
            replacement
                .read_cold_create_workspace(&observed)
                .await
                .unwrap(),
            Some((stored.clone(), default.id, default.profile)),
        );
        let debt = credential_debt(&replacement, &stored, lease).await;
        if failed.credential.source.is_managed() {
            assert_eq!(debt.unwrap().get_str("status").unwrap(), "guard_pending");
        } else {
            assert!(debt.is_none());
        }
        if let Some(guard) = predecessor_guard {
            let predecessor = failed.operation_lease().unwrap();
            assert_eq!(
                credential_debt(&replacement, &failed, predecessor).await,
                Some(guard)
            );
        }
        if let Some((custody, authority)) = supplied {
            let [_, additional] = profiles.as_slice() else {
                panic!("expected both declared Workspace profiles");
            };
            let pin = additional_workspace_pin(&stored, lease, additional);
            let additional_id = WorkspaceId(pin.get_str("id").unwrap().into());
            assert_repaired_launch_publication(
                &store,
                &observed,
                &custody,
                &authority,
                &requested,
                &additional_id,
                additional,
            )
            .await;
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn launch_revive_persists_trigger_cause_and_honors_reuse_origin_mode() {
    let (client, name) = database("launch_revive").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let created = admit_paused(&store, "created", "launch-created").await;
    let SandboxLaunchCommandResult::Accepted(revived) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            created.id.clone(),
            created.owner.clone(),
            "launch-created".into(),
            MINUTE.into(),
            false,
        ))
        .await
        .unwrap()
    else {
        panic!("created sandbox revive was refused");
    };
    assert_eq!(
        revived.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    assert!(matches!(
        revived.sandbox.lifecycle.operation,
        Some(SandboxLifecycleOperation::Revive {
            cause: SandboxReviveCause::TriggerLaunch,
            ..
        })
    ));
    assert_eq!(
        store
            .sandbox_events(&created.id, 0, 10)
            .await
            .unwrap()
            .last()
            .unwrap()
            .kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );

    let older = admit_paused(&store, "older", "launch-older").await;
    assert_eq!(
        store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
                older.id.clone(),
                older.owner.clone(),
                "launch-new".into(),
                MINUTE.into(),
                false,
            ))
            .await
            .unwrap(),
        SandboxLaunchCommandResult::OriginMismatch
    );
    let SandboxLaunchCommandResult::Accepted(reused) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            older.id.clone(),
            older.owner.clone(),
            "launch-new".into(),
            MINUTE.into(),
            true,
        ))
        .await
        .unwrap()
    else {
        panic!("owned older Trigger origin was not reusable");
    };
    assert_eq!(
        reused.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );

    let manual = manual_paused("manual");
    store.create_sandbox(manual.clone()).await.unwrap();
    let SandboxLaunchCommandResult::Accepted(reused) = store
        .schedule_sandbox_launch_command(SandboxLaunchCommand::revive(
            manual.id.clone(),
            manual.owner.clone(),
            "launch-manual".into(),
            MINUTE.into(),
            true,
        ))
        .await
        .unwrap()
    else {
        panic!("owned manual origin was not reusable");
    };
    assert_eq!(
        reused.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    client.database(&name).drop().await.unwrap();
}

async fn admit_paused(store: &MongoSandboxStore, suffix: &str, launch_id: &str) -> Sandbox {
    let fresh = fresh_launch_sandbox(suffix, launch_id);
    seed_launch(store, &fresh).await;
    let mut paused = fresh;
    paused.status = SandboxStatus::Paused;
    paused.credential = sandbox("credential-template").credential;
    paused.credential.reaches = paused.profile.content.service_scopes.clone();
    paused.work = SandboxWorkState::settled(MINUTE.into());
    paused.lifecycle.checkpoints.latest = Some(checkpoint(1));
    paused.updated_at = MINUTE.into();
    paused.revision = 2;
    paused.validate().unwrap();
    store.save_sandbox(1, paused.clone()).await.unwrap();
    paused
}

async fn seed_launch(store: &MongoSandboxStore, sandbox: &Sandbox) {
    // Reproduce the persisted shape of a Launch admitted before numbered Create.
    let admission = SandboxAdmission::new(
        sandbox.clone(),
        SandboxAdmissionName::Exact(sandbox.name.clone()),
        100,
        NOW.into(),
    )
    .unwrap();
    let parent = crate::store::sandboxes::admitted_sandbox_document(
        &admission.sandbox,
        1,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    };
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .sandboxes
        .insert_one(parent)
        .session(&mut session)
        .await
        .unwrap();
    store
        .sandbox_events
        .insert_one(event_document(&event).unwrap())
        .session(&mut session)
        .await
        .unwrap();
    crate::store::sandbox_usage::lifecycle_event(store, &mut session, &event, None)
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error.to_string(),
            crate::store::sandbox_events::TransactionEventError::Driver(error) => error.to_string(),
        })
        .unwrap();
    session.commit_transaction().await.unwrap();
}

fn fresh_launch_sandbox(suffix: &str, launch_id: &str) -> Sandbox {
    let mut value = provisioning_sandbox(&format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.origin = SandboxOrigin::Trigger {
        launch_id: launch_id.into(),
    };
    value.profile.content.service_scopes = vec![layer2_core::ServiceId::new("github")];
    value.profile.digest = layer2_core::profiles::content_digest(&value.profile.content).unwrap();
    value.credential.reaches = vec![layer2_core::ServiceId::new("github")];
    value
}

fn manual_paused(suffix: &str) -> Sandbox {
    let mut value = sandbox(&format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.status = SandboxStatus::Paused;
    value.runtime = None;
    value.work = SandboxWorkState::settled(MINUTE.into());
    value.lifecycle.checkpoints.latest = Some(checkpoint(2));
    value
}

fn checkpoint(epoch: u64) -> SandboxCheckpointRef {
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: format!("checkpoints/launch/{epoch}"),
            sha256: "b".repeat(64),
            writers: WriterState::Held,
        },
        &[],
        NOW,
    )
    .unwrap()
}
