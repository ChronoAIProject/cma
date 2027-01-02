use super::*;
use layer2_core::profiles::{
    content_digest, AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionStore, WorkspaceAdmission, WorkspaceAdmissionKind,
    WorkspaceAdmissionStore, WorkspaceStore,
};
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState, WorktreeStatus,
};
use layer2_core::{AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, WorktreeId};

use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;

async fn admit_early_agent(
    fixture: &ColdFixture,
    parent: &Sandbox,
    at: String,
    prompt: Option<&str>,
) -> layer2_core::sandbox::Agent {
    let store = &fixture.mongo.store;
    let (_, workspace_id, profile) = store
        .read_cold_create_workspace(&fixture.context)
        .await
        .unwrap()
        .unwrap();
    let workspace = Workspace {
        id: workspace_id,
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::SandboxProfile { index: 0 },
        name: profile.content.name.clone(),
        path: "/home/cma/project-0".into(),
        profile,
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(at.clone()),
        next_worktree_number: 1,
        created_at: at.clone(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    };
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: workspace.clone(),
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: at.clone(),
        })
        .await
        .unwrap();
    let content = AgentProfileContent {
        isolated_agent: false,
        model: Some("gpt-test".into()),
        thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Autonomous,
        skills: vec![],
        system_prompt: String::new(),
    };
    let origin = AgentOrigin::Lifecycle {
        operation_id: "bootstrap-home-race".into(),
    };
    let creation_key = format!("lifecycle:{}", content_digest(&origin).unwrap());
    let first_message = prompt.map(|text| {
        let mut first =
            layer2_core::sandbox::FirstMessageRecord::new(&creation_key, text, &at).unwrap();
        first.purpose = Some(layer2_core::sandbox::FirstMessagePurpose::Task);
        first
    });
    let result = store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: prompt.map(|_| layer2_core::resource_access::ResourceActor::Human {
                subject: parent.owner.clone(),
            }),
            owner: parent.owner.clone(),
            workspace_id: workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: AgentProfileSnapshot {
                id: AgentProfileId::generate(),
                revision: 1,
                digest: content_digest(&content).unwrap(),
                content,
            },
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            title: None,
            first_message,
            creation_key,
            origin,
            event_at: at,
        })
        .await
        .unwrap();
    let creation = result.creation();
    assert_eq!(creation.agent.status, AgentStatus::Starting);
    let startup = creation.agent.operation_lease().unwrap();
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    assert_eq!(startup.phase, OpExecPhase::Executing);
    assert_eq!(creation.agent.workspace_id, workspace.id);
    assert!(creation.agent.ready_at.is_none());
    assert_eq!(creation.worktree.status, WorktreeStatus::Creating);
    assert!(creation.worktree.base_commit.is_empty());
    let current = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(current.status, WorkspaceStatus::Preparing);
    creation.agent.clone()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_home_receipt_survives_concurrent_early_agent_admission_without_reallocating() {
    let fixture =
        ColdFixture::open_for_route_and_origin(Vec::new(), None, None, Some("bootstrap-home-race"))
            .await;
    fixture.accept_managed_key().await;
    let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
    pools.delay_claim_reply.store(true, Ordering::SeqCst);
    let worker = super::assignment::mongo_native_worker(
        &fixture,
        pools.clone(),
        &fixture.context.lease.owner_member,
        false,
    );
    let original_claim;
    let admission_at;
    {
        let mut create = Box::pin(fixture.execute(&worker));
        tokio::select! {
            result = &mut create => panic!("Create finished before the held Claim: {:?}", result.err()),
            result = tokio::time::timeout(Duration::from_secs(10), pools.entered.notified()) => {
                result.expect("fixture must have created and held the Claim");
            }
        }
        original_claim = pools.claim.lock().unwrap().clone().unwrap();
        let before = fixture.read().await;
        let reservation = before
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .native_pool
            .as_ref()
            .unwrap();
        assert!(reservation.claim.is_none());
        admission_at = rfc3339_at(SystemTime::now() + Duration::from_secs(1));
        admit_early_agent(&fixture, &before, admission_at.clone(), None).await;
        let admitted = fixture.read().await;
        assert!(admitted.revision > before.revision);
        assert_eq!(admitted.last_activity_at, admission_at);
        pools.resume.notify_one();
        create.await.unwrap();
    }
    let provisioned = fixture.read().await;
    assert_eq!(provisioned.status, SandboxStatus::Provisioning);
    assert_eq!(provisioned.operation_lease(), Some(&fixture.context.lease));
    assert_eq!(fixture.context.lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(fixture.context.lease.phase, OpExecPhase::Executing);
    let binding = provisioned.runtime.as_ref().unwrap();
    assert_eq!(binding.provision_generation, Some(1));
    assert!(binding.boot_id.is_some());
    assert!(!provisioned.credential.delivered);
    assert!(provisioned.work.lease.is_none());
    assert_eq!(provisioned.work.attempts, 0);
    assert_eq!(provisioned.last_activity_at, admission_at);
    let home = provisioned.lifecycle.home.unwrap();
    let claim = home.native_pool.unwrap().claim.unwrap();
    assert_eq!(pools.claim_creations.load(Ordering::SeqCst), 1);
    assert_eq!(claim.uid, original_claim.uid);
    assert_eq!(claim.request, original_claim.request);
    assert_eq!(home.receipt.unwrap().storage_generation, "pvc-uid");
    {
        let calls = pools.calls.lock().unwrap();
        assert_eq!(calls.iter().filter(|call| **call == "claim").count(), 1);
        assert_eq!(calls.iter().filter(|call| **call == "select").count(), 1);
        assert_eq!(calls.iter().filter(|call| **call == "adopt").count(), 1);
        assert!(!calls.contains(&"reclaim") && !calls.contains(&"cleanup"));
    }
    fixture.mongo.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_create_rollback_settles_early_agent_and_first_command_atomically() {
    rollback_early_agent(CreateFailure::Parent).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn access_gap_create_deadline_releases_the_only_place_and_a_new_creation_works() {
    rollback_early_agent(CreateFailure::Waiting).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn access_gap_off_and_unrecognized_answers_preserve_immediate_create_rollback() {
    for failure in [
        CreateFailure::Off,
        CreateFailure::Refused,
        CreateFailure::Unknown,
    ] {
        rollback_early_agent(failure).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn access_gap_temporary_probe_failures_retry_until_the_ordinary_create_deadline() {
    rollback_early_agent(CreateFailure::Fault).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CreateFailure {
    Parent,
    Waiting,
    Off,
    Refused,
    Unknown,
    Fault,
}

async fn rollback_early_agent(case: CreateFailure) {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, FencedTimeoutGuard, Outcome, PhaseBError,
    };
    use axum::http::StatusCode;
    use layer2_core::sandbox::agent_io::{
        AdmissionReceipt, AgentCommandStore, AgentResponseStatus,
    };
    use layer2_core::sandbox::store::{AgentLogStore, AgentStore, WorktreeStore};
    use layer2_core::sandbox::AgentLogKind;
    use mongodb::bson::{doc, Document};
    use CreateFailure::*;

    let operation = Some("bootstrap-home-race");
    let (fixture, auth) = if case == Parent {
        (
            ColdFixture::open_for_route_and_origin(vec![], None, None, operation).await,
            None,
        )
    } else {
        // The sign-in precedes real admission. The issuer ends it on the next
        // ordinary renewal (inside its 60 s margin) or refuses the first read.
        let lifetime = if case == Refused { 3600 } else { 30 };
        let (fixture, auth) = ColdFixture::open_signed(operation, lifetime).await;
        (fixture, Some(auth))
    };
    let store = &fixture.mongo.store;
    let at = layer2_core::now_rfc3339();
    let agent = admit_early_agent(
        &fixture,
        &fixture.read().await,
        at.clone(),
        Some("Synthetic task"),
    )
    .await;
    let database = fixture
        .mongo
        .client
        .database(&fixture.mongo.rows.namespace().db);
    let agents = database.collection::<Document>("agents");
    let filter = doc! {"_id": agent.id.as_str()};
    let row = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let first: AdmissionReceipt = mongodb::bson::deserialize_from_document(
        row.get_document("startup_command").unwrap().clone(),
    )
    .unwrap();
    let command_id = &first.envelope.command_id;
    let before = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(before.status, AgentResponseStatus::Queued);
    let worker = &fixture.harness.worker;
    let phases = store.sandbox_phases("provisioning");
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    let guard = FencedTimeoutGuard::new(&phases, &clock);
    let mut ctx = fixture.context.clone();
    let deadline_expected = matches!(case, Waiting | Fault);
    let failure = if case == Parent {
        PhaseBError::Fatal
    } else {
        use crate::sandbox::credential::{CredentialError, SandboxCredentialCustody};
        let parent = fixture.read().await;
        let provider = &fixture.credentials;
        match case {
            Off | Refused => provider.probe_reply(StatusCode::FORBIDDEN, "exchange_not_allowed"),
            Unknown => provider.probe_reply(StatusCode::UNAUTHORIZED, "invalid_client"),
            Fault => provider.probe_reply(StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            Waiting => (),
            Parent => unreachable!(),
        }
        if case == Refused {
            provider.refuse_read(Some(StatusCode::UNAUTHORIZED));
        }
        let issue = || {
            provider.controller.issue_for_create(
                &fixture.custody,
                &parent,
                &ctx,
                std::time::SystemTime::now(),
            )
        };
        let error = issue().await.unwrap_err();
        match case {
            Waiting => assert_eq!(error, CredentialError::WaitingForAccess),
            Fault => assert!(matches!(error, CredentialError::Unavailable(_))),
            Refused => assert_eq!(
                error,
                CredentialError::Security("identity service returned HTTP 401".into())
            ),
            Off | Unknown => assert_eq!(
                error,
                CredentialError::Security("the owner has no renewable NyxID authority".into())
            ),
            Parent => unreachable!(),
        }
        let refusal = crate::sandbox::worker::create_issuance_refusal(store, &ctx, error).await;
        if deadline_expected {
            assert!(matches!(refusal, PhaseBError::RetryAfter(_)));
        } else {
            assert!(matches!(refusal, PhaseBError::Fatal));
        }
        assert_eq!(provider.probes(), 1);
        if case == Fault {
            provider.probe_reply(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable");
            let retry = issue().await.unwrap_err();
            assert!(matches!(retry, CredentialError::Unavailable(_)));
            assert!(matches!(
                crate::sandbox::worker::create_issuance_refusal(store, &ctx, retry).await,
                PhaseBError::RetryAfter(_)
            ));
            assert_eq!(provider.probes(), 2);
        }
        let receipt = fixture
            .mongo
            .rows
            .find_one(doc! {"_id":ctx.resource_id()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.contains_key("op_key_access"), case == Waiting);
        assert!(fixture.custody.issuance(&parent).await.unwrap().is_none());
        assert!(provider.mint_requests().is_empty());
        assert_eq!(
            provider.read_counts(),
            if case == Refused { (1, 0) } else { (0, 1) }
        );
        refusal
    };
    if deadline_expected {
        let deadline = phases.server_time_ms().await.unwrap() - 1;
        let changed = fixture
            .mongo
            .rows
            .update_one(
                doc! {"_id":ctx.resource_id()},
                doc! {"$set":{"op_lease.deadline_at_ms":deadline}},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
        ctx.lease.deadline_at_ms = deadline;
    }
    let result = guard
        .run(
            &ctx,
            async {
                assert!(!deadline_expected);
                Err(failure)
            },
            async |fenced| {
                let proof = worker
                    .fence_create_allocation(store, fenced)
                    .await?
                    .unwrap();
                let result = worker.capture_create_rollback(store, fenced, proof).await?;
                Ok(result.map(|(proof, receipt)| (proof, (fenced.clone(), receipt))))
            },
            async |()| panic!("failed Create cannot publish success"),
            async |(proof, (fenced, receipt)), cause| {
                let commit = || {
                    store.commit_create_rollback(
                        &fenced,
                        proof.clone(),
                        cause,
                        receipt.clone(),
                        &at,
                    )
                };
                agents
                    .update_one(
                        filter.clone(),
                        doc! {"$set": {"op_lease.op_id": "foreign-startup"}},
                    )
                    .await
                    .unwrap();
                assert_eq!(commit().await, Err(SandboxStoreError::Conflict));
                assert_eq!(fixture.read().await.status, SandboxStatus::Provisioning);
                assert_eq!(
                    store
                        .get_workspace(&agent.workspace_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .status,
                    WorkspaceStatus::Preparing
                );
                assert_eq!(
                    store.get_agent(&agent.id).await.unwrap().unwrap().status,
                    AgentStatus::Starting
                );
                assert_eq!(
                    store.get_command(command_id).await.unwrap().unwrap(),
                    before
                );
                agents
                    .replace_one(filter.clone(), row.clone())
                    .await
                    .unwrap();
                let original = commit().await?;
                assert_eq!(original, Confirmed::Applied(()));
                assert_eq!(commit().await?, Confirmed::Replayed(()));
                Ok(original)
            },
        )
        .await
        .unwrap();
    assert_eq!(result, Outcome::RolledBack);
    let reopened = crate::store::MongoSandboxStore::open(&fixture.mongo.client, database.name())
        .await
        .unwrap();
    assert_eq!(
        reopened
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Failed
    );
    assert_eq!(
        reopened
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Failed
    );
    assert_eq!(
        reopened
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    let failed = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        if case == Waiting {
            "sandbox_create_access_timeout"
        } else {
            "agent_parent_failed"
        }
    );
    assert!(failed.operation_lease().is_none());
    assert!(failed.has_no_runtime_effects());
    assert_eq!(
        failed.conversation.first_message.as_ref().unwrap().state,
        layer2_core::sandbox::FirstMessageDelivery::Failed
    );
    let logs = reopened.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                }
            ))
            .count(),
        1
    );
    let terminal = reopened.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(terminal.status, AgentResponseStatus::Failed);
    assert_eq!(terminal.revision, before.revision + 1);
    assert_eq!(terminal.receipt, first);
    assert!(terminal.work.dispatch.is_none());
    if let Some(auth) = auth {
        use crate::sandbox::credential::SandboxCredentialCustody;
        use layer2_core::sandbox::store::{
            SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
        };
        let parent = fixture.read().await;
        let failure = parent.failure.as_ref().unwrap();
        let (class,detail) = match case {
            Waiting => ("sandbox_create_access_timeout","Your permission for CMA did not arrive in time, so no Agent was created. You can start again. If NyxID says that your Sandbox place is still in use, retire the failed Sandbox first: choose Retire environment on the Sandboxes page in NyxID, or call DELETE /api/v1/sandboxes/{id} through NyxID."),
            Fault => ("sandbox_create_timeout","Sandbox creation did not complete"),
            _ => ("sandbox_create_refused","Sandbox creation did not complete"),
        };
        assert_eq!(failure.class, class);
        assert_eq!(failure.detail, detail);
        assert_eq!(
            reopened
                .get_workspace(&agent.workspace_id)
                .await
                .unwrap()
                .unwrap()
                .failed
                .as_ref(),
            Some(failure)
        );
        assert!(parent.lifecycle.owner_slot_released);
        assert!(parent.runtime.is_none() && parent.lifecycle.home.is_none());
        assert!(parent.credential.current.is_none() && parent.credential.pending.is_none());
        assert!(fixture.custody.issuance(&parent).await.unwrap().is_none());
        assert!(fixture.credentials.mint_requests().is_empty());
        assert!(parent.in_flight_operation().is_none());
        assert!(parent.work.lease.is_none());
        fixture.credentials.refuse_read(None);
        ColdFixture::sign_in(&auth, &parent.owner, "fresh-token", 3600).await;
        let fresh = Harness::new(Vec::new(), 0, Duration::ZERO)
            .await
            .create()
            .await;
        let id = fresh.id.clone();
        assert_eq!(fresh.owner, parent.owner);
        assert_ne!(id, parent.id);
        let name = SandboxAdmissionName::Allocate(fresh.name.clone());
        store
            .admit_sandbox(
                SandboxAdmission::new(fresh, name, 1, layer2_core::now_rfc3339()).unwrap(),
            )
            .await
            .unwrap();
        let next = store.get_sandbox(&id).await.unwrap().unwrap();
        let operation = store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        fixture
            .credentials
            .controller
            .issue_for_create(
                &fixture.custody,
                &next,
                &operation,
                std::time::SystemTime::now(),
            )
            .await
            .unwrap();
        assert_eq!(fixture.credentials.mint_requests().len(), 1);
    }
    fixture.mongo.drop_database().await;
}

#[tokio::test]
async fn native_home_receipt_conflict_preserves_successor_lease_and_retirement() {
    for retiring in [false, true] {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let pools = pools(&harness, &[]);
        pools.delay_claim_reply.store(true, Ordering::SeqCst);
        let (adapter, mut parent) =
            super::assignment::reserved_assignment(&harness, &created, pools.clone()).await;
        let store = harness.store.clone();
        let job = tokio::spawn(async move {
            super::assignment::save_assignment_claim(&store, &adapter, &mut parent).await
        });
        tokio::time::timeout(Duration::from_secs(2), pools.entered.notified())
            .await
            .unwrap();
        if retiring {
            harness
                .service
                .delete(
                    &caller("owner", [Capability::DeleteOwnSandbox]),
                    &created.id,
                )
                .await
                .unwrap();
        } else {
            let current = harness.stored(&created.id).await;
            harness
                .store
                .claim_sandbox_work(
                    &created.id,
                    "successor",
                    current.work.lease.unwrap().expires_at,
                    rfc3339_at(start_time(&created) + Duration::from_secs(7200)),
                )
                .await
                .unwrap()
                .unwrap();
        }
        let changed = harness.stored(&created.id).await;
        pools.resume.notify_one();
        assert_eq!(job.await.unwrap(), Err(SandboxStoreError::Conflict));
        assert_eq!(harness.stored(&created.id).await, changed);
        assert!(pools.claim.lock().unwrap().is_some());
        assert!(pools.disk.lock().unwrap().is_none());
        assert!(!pools.calls.lock().unwrap().contains(&"adopt"));
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn access_gap_preparation_renews_once_before_reservation_and_never_repeats_a_mint() {
    use crate::sandbox::credential::{CredentialError, SandboxCredentialCustody};
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use axum::http::StatusCode;
    use std::time::SystemTime;

    let (fixture, auth) = ColdFixture::open_signed(None, 3600).await;
    let parent = fixture.read().await;
    let ctx = &fixture.context;
    let store = &fixture.mongo.store;
    let provider = &fixture.credentials;
    let credentials = &provider.controller;
    let issue = || credentials.issue_for_create(&fixture.custody, &parent, ctx, SystemTime::now());
    provider.refuse_read(Some(StatusCode::FORBIDDEN));
    assert!(matches!(issue().await, Err(CredentialError::Security(_))));
    assert_eq!(provider.read_counts(), (1, 0));
    assert_eq!(provider.probes(), 0);
    provider.refuse_read(Some(StatusCode::UNAUTHORIZED));
    for attempt in 0..3 {
        let error = issue().await.unwrap_err();
        assert_eq!(error, CredentialError::WaitingForAccess);
        assert_eq!(provider.probes(), 1);
        assert!(fixture.custody.key_offer_confirmed(ctx).await.unwrap());
        let mut other = ctx.clone();
        other.lease.op_id.push_str("-successor");
        assert!(!fixture.custody.key_offer_confirmed(&other).await.unwrap());
        // Lose the first reply before the worker can mark a wait. Both the
        // positive receipt and the later wait must avoid another probe.
        if attempt != 0 {
            assert!(matches!(
                crate::sandbox::worker::create_issuance_refusal(store, ctx, error).await,
                PhaseBError::RetryAfter(_)
            ));
        }
        assert_eq!(provider.read_counts(), (2, 1));
        assert!(fixture.custody.issuance(&parent).await.unwrap().is_none());
        assert!(provider.mint_requests().is_empty());
    }
    provider.refuse_read(None);
    ColdFixture::sign_in(&auth, &parent.owner, "replacement", 3600).await;
    let first = issue().await.unwrap();
    assert!(!store.note_key_access(ctx, None).await.unwrap());
    assert!(!fixture.custody.remember_key_offer(ctx).await.unwrap());
    assert!(!fixture.custody.key_offer_confirmed(ctx).await.unwrap());
    assert_eq!(provider.probes(), 1);
    let replay = issue().await.unwrap();
    assert_eq!(first.authority, replay.authority);
    assert_eq!(provider.mint_requests().len(), 1);
    fixture.mongo.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn access_gap_off_signing_in_again_before_the_key_step_needs_no_probe() {
    let (fixture, auth) = ColdFixture::open_signed(None, 30).await;
    let parent = fixture.read().await;
    let provider = &fixture.credentials;
    provider.probe_reply(axum::http::StatusCode::FORBIDDEN, "exchange_not_allowed");
    assert!(auth
        .delegated_credential_for(&parent.owner)
        .await
        .unwrap()
        .is_none());
    assert_eq!(provider.read_counts(), (0, 1));
    ColdFixture::sign_in(&auth, &parent.owner, "replacement", 3600).await;
    fixture.accept_managed_key().await;
    assert_eq!(provider.probes(), 0);
    assert_eq!(provider.read_counts(), (1, 1));
    fixture.mongo.drop_database().await;
}
