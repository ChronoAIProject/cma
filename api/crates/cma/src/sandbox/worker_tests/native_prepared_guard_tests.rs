use super::*;
use crate::sandbox::native_prepared::{complete_step, prepare_step_with_proof};
use crate::store::native_prepared::NativePreparedWorkspaceProof;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;

#[path = "prepared_terminal_commit_tests.rs"]
mod prepared_terminal_commit_tests;

async fn completed(
    harness: &Harness,
    pools: &Arc<Pools>,
) -> (WarmSandbox, NativePreparedWorkspaceProof) {
    let mut record = reservation(harness).await;
    let mut proof = None;
    let policy = layer3_adapter::HomeVolumePolicy {
        mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    for _ in 0..20 {
        (record, proof) = prepare_step_with_proof(
            adapter(harness, pools.clone()).as_ref(),
            "test",
            &record,
            &policy,
            proof,
        )
        .await
        .unwrap();
        record = persist(harness, record).await;
        if record.state == WarmSandboxState::Ready {
            let proof = proof.expect("actual workspace receipts must be retained");
            proof.validate(&record).unwrap();
            return (record, proof);
        }
    }
    panic!("native preparation did not finish");
}

fn guarded_errors() -> [AdapterError; 4] {
    [
        NativeClaimGuardReason::Pending,
        NativeClaimGuardReason::TimedOut,
        NativeClaimGuardReason::CrashLoop,
        NativeClaimGuardReason::Restarting,
    ]
    .map(AdapterError::NativeClaimNotReady)
}

#[tokio::test]
async fn prepared_startup_preserves_the_original_conversation_across_takeover() {
    use crate::sandbox::native_prepared::{
        prepared_create_request, prepared_worktree_branch, verify_prepared_create_receipt,
    };
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::DeterministicKeyTree;
    use layer3_adapter::wire::v4::{
        CredentialPlan, PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse,
        PreparedAgentResources,
    };

    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (mut prepared, _) = completed(&harness, &pools).await;
    let mut parent = harness.stored(&prepared.id).await;
    parent.runtime = prepared.runtime.clone();
    parent.profile = prepared.plan.profile.clone();
    parent.lifecycle.home = prepared.home.clone();
    parent.work.prepared_installation_digest = prepared.installed_request_sha256.clone();
    prepared.state = WarmSandboxState::Claimed;
    let mut ctx = OperationContext {
        resource: OperationResource::Sandbox,
        sandbox_id: parent.id.clone(),
        lease: ActiveOpLease::successor(
            None,
            "fixture-create".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "original".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            claim: None,
            controller: None,
        },
    };
    let credential = CredentialPlan {
        value: layer3_adapter::RuntimeCredential::new("fixture-key"),
        custody_generation: Some(1),
        github_route: None,
    };
    let original = prepared_create_request(&parent, &prepared, &ctx, credential.clone()).unwrap();
    let original_agent = &prepared.workspaces[0].agents[0];
    assert_eq!(
        original.request.resources.agent_id.as_str(),
        original_agent.id.as_str()
    );
    assert_eq!(
        original.request.conversation_id.to_string(),
        original_agent.conversation_id.as_deref().unwrap()
    );
    ctx.lease = ctx.lease.take_over("successor".into(), 6_000).unwrap();
    ctx.owner_epoch += 1;
    let successor = prepared_create_request(&parent, &prepared, &ctx, credential.clone()).unwrap();
    assert_eq!(original.authority_fence + 1, successor.authority_fence);
    assert_eq!(original.request, successor.request);
    assert_eq!(original.provenance, successor.provenance);

    let branch = prepared_worktree_branch(parent.id.as_str());
    let slot = &successor.request.resources.agent_id;
    let resource_receipt = PreparedAgentResources {
        agent_id: slot.clone(),
        worktree_path: "/home/cma/workspace/.worktrees/wt-1".into(),
        branch: branch.clone(),
        base_commit: successor.request.resources.base.clone(),
        home: format!("/home/cma/.cma/agents/{}/home", slot.as_str()),
    };
    let response = PrepareAgentResourcesResponse::new(
        successor.authority_fence,
        PrepareAgentResourcesReceipt {
            rt_op_id: successor.request.rt_op_id.clone(),
            resources: resource_receipt,
            conversation_id: successor.request.conversation_id.clone(),
            output_stream_id: uuid::Uuid::from_u128(1),
        },
    );
    verify_prepared_create_receipt(&successor, &response, &branch).unwrap();
    assert!(verify_prepared_create_receipt(&original, &response, &branch).is_err());
    let mut other = response.clone();
    other.receipt.resources.worktree_path.push_str("-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.resources.branch.push_str("-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.resources.home.push_str("-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.conversation_id = layer3_adapter::ConversationId::new("conv-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.resources.agent_id = layer3_adapter::AgentSlot::new("agt_other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.rt_op_id.push_str("-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response.clone();
    other.receipt.resources.base_commit = ["c".repeat(40), "d".repeat(40)]
        .into_iter()
        .find(|commit| commit != &response.receipt.resources.base_commit)
        .unwrap();
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());
    let mut other = response;
    other.receipt.output_stream_id = uuid::Uuid::nil();
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());

    let mut other_parent = parent.clone();
    other_parent.work.prepared_installation_digest = None;
    assert!(prepared_create_request(&other_parent, &prepared, &ctx, credential.clone()).is_err());

    let mut other_parent = parent.clone();
    other_parent.lifecycle.home.as_mut().unwrap().released = true;
    assert!(prepared_create_request(&other_parent, &prepared, &ctx, credential.clone()).is_err());

    parent.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32));
    assert!(prepared_create_request(&parent, &prepared, &ctx, credential).is_err());
}

#[tokio::test]
async fn native_prepared_claim_guard_retains_exact_authority_and_workspace_proof() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (completed, proof) = completed(&harness, &pools).await;
    let calls = pools.calls.lock().unwrap().clone();
    let requests = harness.backend.requests().await.len();
    for state in [WarmSandboxState::Preparing, WarmSandboxState::Bootstrapping] {
        let mut original = completed.clone();
        original.state = state;
        original.validate().unwrap();
        for original_proof in [None, Some(&proof)] {
            for error in guarded_errors()
                .into_iter()
                .chain([AdapterError::Unavailable("pending".into())])
            {
                let (next, retained, delay) = complete_step(&original, original_proof, Err(error));
                assert_eq!(
                    next, original,
                    "all Claim/member/PVC and hierarchy authority must survive"
                );
                assert_eq!(retained.as_ref(), original_proof);
                assert_eq!(delay, 5);
                let home = next.home.as_ref().unwrap();
                let native = home.native_pool.as_ref().unwrap();
                assert_eq!(native.claim.as_ref().unwrap().uid, "claim-uid");
                assert_eq!(
                    native.claim.as_ref().unwrap().sandbox_name.as_deref(),
                    Some("warm-member")
                );
                assert_eq!(home.receipt.as_ref().unwrap().storage_generation, "pvc-uid");
                assert!(native.cleanup.is_none());
                assert!(!native.cleaned && !home.released);
                assert!(matches!(
                    retire_step(adapter(&harness, pools.clone()).as_ref(), &next).await,
                    Err(AdapterError::Rejected(_))
                ));
            }
        }
    }
    assert_eq!(*pools.calls.lock().unwrap(), calls);
    assert_eq!(harness.backend.requests().await.len(), requests);
}

#[tokio::test]
async fn native_prepared_claim_guard_keeps_ready_and_retiring_maintenance_policy() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (original, proof) = completed(&harness, &pools).await;
    for state in [WarmSandboxState::Ready, WarmSandboxState::Retiring] {
        let mut original = original.clone();
        original.state = state;
        for error in guarded_errors()
            .into_iter()
            .chain([AdapterError::Unavailable("maintenance".into())])
        {
            let (mut next, retained, delay) = complete_step(&original, Some(&proof), Err(error));
            assert_eq!(next.state, WarmSandboxState::Retiring);
            assert!(retained.is_none());
            assert_eq!(delay, 30);
            next.state = original.state;
            assert_eq!(next, original);
        }
    }
    for state in [WarmSandboxState::Preparing, WarmSandboxState::Bootstrapping] {
        let mut original = original.clone();
        original.state = state;
        let (next, retained, delay) = complete_step(
            &original,
            Some(&proof),
            Err(AdapterError::Rejected("invalid authority".into())),
        );
        assert_eq!(next.state, WarmSandboxState::Retiring);
        assert_eq!(next.home, original.home);
        assert!(retained.is_none());
        assert_eq!(delay, 30);
    }
}

#[tokio::test]
async fn native_prepared_claim_guard_success_keeps_completed_effect_and_schedule() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let pools = pools(&harness, &[]);
    let (original, proof) = completed(&harness, &pools).await;
    for (state, expected_delay) in [
        (WarmSandboxState::Bootstrapping, 0),
        (WarmSandboxState::Ready, 5),
    ] {
        let mut completed = original.clone();
        completed.state = state;
        let (next, retained, delay) = complete_step(
            &original,
            None,
            Ok((completed.clone(), Some(proof.clone()))),
        );
        assert_eq!(next, completed);
        assert_eq!(retained, Some(proof.clone()));
        assert_eq!(delay, expected_delay);
    }
}

pub(in crate::sandbox::worker_tests) async fn assert_prepared_terminal_transactions(
    client: &mongodb::Client,
    prefix: &str,
) {
    prepared_terminal_transactions(client, prefix, None).await;
}

async fn prepared_terminal_transactions(
    client: &mongodb::Client,
    prefix: &str,
    reply_loss: Option<(
        &prepared_terminal_commit_tests::CommitReplyLoss,
        prepared_terminal_commit_tests::CommitFault,
    )>,
) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        RollbackCause, TimeoutPersistence,
    };
    use crate::sandbox::worker::native_create::{CreateRollbackReceipt, PreparedCreateReceipt};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::wire::v4::{
        PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    };
    use mongodb::bson::{doc, Document};

    for rollback in [false, true] {
        let name = format!("{prefix}_prepared_{rollback}");
        let database = client.database(&name);
        let store = MongoSandboxStore::open(client, &name).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let parent = harness.create().await;
        let parent = if reply_loss.is_some() {
            store
                .claimed_create_fixture(
                    parent,
                    serde_json::json!({
                        "name": "Prepared fixture",
                        "initial_message": "Inspect the retained workspace"
                    }),
                )
                .await
        } else {
            store.claimed_prepared_create_fixture(parent).await
        };
        if reply_loss.is_some() && rollback {
            database
                .collection::<Document>("sandbox_admissions")
                .update_one(
                    doc! {"_id": parent.owner.as_str()},
                    doc! {
                        "$inc": {"fence": 1_i64},
                        "$setOnInsert": {"document_schema_version": 1_i64},
                    },
                )
                .upsert(true)
                .await
                .unwrap();
        }
        let at = layer2_core::now_rfc3339();
        let mut ctx = store
            .stage_prepared_create_fixture(&parent, &at, true)
            .await;
        let lineage = store
            .read_owned_prepared_create(&parent)
            .await
            .unwrap()
            .unwrap();
        let workspace = &lineage.reserved.workspaces[0];
        let member = &workspace.agents[0];
        let rows = [
            ("workspaces", workspace.id.as_str()),
            ("worktrees", member.worktree_id.as_str()),
            ("agents", member.id.as_str()),
        ];
        let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
        let authority = provider
            .controller
            .issue_for_create(&custody, &parent, &ctx, SystemTime::now())
            .await
            .unwrap()
            .authority;
        if rollback {
            assert_eq!(
                store
                    .sandbox_phases("provisioning")
                    .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
                    .await
                    .unwrap(),
                Confirmed::Applied(RollbackCause::EffectRefused)
            );
            ctx.lease.phase = OpExecPhase::FencingRollback;
        }
        let success = |claim: &OperationContext| PreparedCreateReceipt {
            parent: parent.clone(),
            lineage: lineage.clone(),
            credential: authority.clone(),
            resources: PrepareAgentResourcesResponse::new(
                claim.lease.op_fence,
                PrepareAgentResourcesReceipt {
                    rt_op_id: claim
                        .keys()
                        .supervisor_operation_key("prepare_agent_resources")
                        .to_string(),
                    resources: PreparedAgentResources {
                        agent_id: layer3_adapter::AgentSlot::new(member.id.as_str()),
                        worktree_path: "/home/cma/workspace/.worktrees/wt-1".into(),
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
        let proof = |claim: &OperationContext| {
            QuiescenceProof::confirm(
                claim,
                QuiescenceEvidence::Allocation {
                    authority: QuiescenceAuthority {
                        action_key: claim.quiescence_key().to_string(),
                        runtime_generation: claim.runtime_generation,
                        owner_member: claim.lease.owner_member.clone(),
                        owner_epoch: claim.owner_epoch,
                    },
                    target: claim.quiescence_target.clone(),
                    late_requests_fenced: true,
                    inventory_complete: true,
                    surviving_pods: 0,
                },
            )
            .unwrap()
        };
        let startup = if rollback || reply_loss.is_some() {
            Some(store.read_rollback_startup(&parent).await.unwrap())
        } else {
            None
        };
        // A prepared rollback publishes only with its proved compute
        // checkpoint, recorded under the original operation.
        let checkpoint = if rollback {
            let home = parent.lifecycle.home.as_deref().unwrap();
            let native = home.native_pool.as_deref().unwrap();
            let origin = home.receipt.as_ref().unwrap().native_authority.as_deref();
            let checkpoint = layer3_adapter::agent_sandbox::NativePoolCleanup {
                request: native.request.clone(),
                claim: native.claim.clone(),
                members: vec![layer3_adapter::agent_sandbox::NativePoolMember::new(
                    native.claim.as_ref().unwrap().sandbox_name.clone().unwrap(),
                    origin.unwrap().sandbox_uid.clone(),
                    Some(origin.unwrap().pvc_uid.clone()),
                )],
            };
            assert!(store
                .checkpoint_prepared_claim_cleanup(&ctx, None, &checkpoint)
                .await
                .unwrap());
            Some(checkpoint)
        } else {
            None
        };
        let failed = || CreateRollbackReceipt {
            parent: parent.clone(),
            startup: startup.as_ref().map(|startup| {
                crate::sandbox::worker::native_create::CreateStartup {
                    agent: startup.agent.clone(),
                    lease: startup.lease.clone(),
                    receipt: startup.receipt.clone(),
                    hold: startup.hold.clone(),
                }
            }),
            observed_home: None,
            detached_home: None,
            claim_cleanup: checkpoint.clone(),
        };
        let publish = async |store: &MongoSandboxStore, claim: &OperationContext, at: &str| {
            if rollback {
                store
                    .commit_create_rollback(
                        claim,
                        proof(claim),
                        RollbackCause::EffectRefused,
                        failed(),
                        at,
                    )
                    .await
            } else {
                store
                    .commit_prepared_create(claim, &custody, success(claim), at)
                    .await
            }
        };
        let parent_row = database.collection::<Document>("sandboxes");
        let filter = doc! {"_id": parent.id.as_str()};
        let events_before = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
        for (collection, id) in rows {
            let child = database.collection::<Document>(collection);
            let query = doc! {"_id": id};
            let original = child.find_one(query.clone()).await.unwrap().unwrap();
            child
                .update_one(
                    query.clone(),
                    doc! {"$set": {"op_lease.op_id": "foreign-child-operation"}},
                )
                .await
                .unwrap();
            let rejected = publish(&store, &ctx, &at).await;
            assert_eq!(rejected, Err(SandboxStoreError::Conflict), "{collection}");
            assert_eq!(
                parent_row
                    .find_one(filter.clone())
                    .await
                    .unwrap()
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "provisioning"
            );
            assert_eq!(
                store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
                events_before
            );
            child.replace_one(query, original).await.unwrap();
        }
        let original_command = if reply_loss.is_some() {
            Some(
                prepared_terminal_commit_tests::first_command(
                    &database,
                    &store,
                    startup.as_ref().unwrap().receipt.as_ref().unwrap(),
                )
                .await,
            )
        } else {
            None
        };
        use prepared_terminal_commit_tests::{CommitFault, TerminalSnapshot};
        let ctx = match reply_loss {
            None => {
                assert_eq!(
                    publish(&store, &ctx, &at).await.unwrap(),
                    Confirmed::Applied(())
                );
                ctx
            }
            Some((loss, CommitFault::Committed)) => {
                let before = loss.arm(CommitFault::Committed).await;
                let applied = publish(&store, &ctx, &at).await;
                loss.finish(before).await;
                assert_eq!(applied.unwrap(), Confirmed::Replayed(()));
                ctx
            }
            Some((loss, CommitFault::Uncommitted)) => {
                let original = TerminalSnapshot::read(&database, &store, &parent.id).await;
                let before = loss.arm(CommitFault::Uncommitted).await;
                let refused = publish(&store, &ctx, &at).await;
                let abandoned = loss.finish(before).await;
                assert!(matches!(refused, Err(SandboxStoreError::Unavailable(_))));
                TerminalSnapshot::read(&database, &store, &parent.id)
                    .await
                    .assert_uncommitted(original, &ctx);
                let successor = loss
                    .reclaim_after_process_exit(abandoned, &database, &store, &ctx)
                    .await;
                let acquired = TerminalSnapshot::read(&database, &store, &parent.id).await;
                // A stale receipt/proof may name the same Claim and command, but must not publish.
                loss.clear_commits();
                assert_eq!(
                    publish(&store, &ctx, &at).await.unwrap(),
                    Confirmed::StaleFence
                );
                loss.assert_no_commit();
                assert_eq!(
                    TerminalSnapshot::read(&database, &store, &parent.id).await,
                    acquired
                );
                assert_eq!(
                    success(&successor).resources.receipt,
                    success(&ctx).resources.receipt
                );
                // The successor uses the same physical finality and fresh write authority.
                if rollback {
                    assert_eq!(
                        store.prepared_claim_cleanup(&successor).await.unwrap(),
                        Some(checkpoint.clone())
                    );
                }
                loss.clear_commits();
                assert_eq!(
                    publish(&store, &successor, &at).await.unwrap(),
                    Confirmed::Applied(())
                );
                loss.assert_one_commit();
                successor
            }
        };
        let snapshot = async || {
            let mut snapshots = Vec::new();
            for (collection, id) in rows {
                snapshots.push(
                    database
                        .collection::<Document>(collection)
                        .find_one(doc! {"_id": id})
                        .await
                        .unwrap()
                        .unwrap(),
                );
            }
            let debts = database
                .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
                .count_documents(doc! {"sandbox_id": parent.id.as_str()})
                .await
                .unwrap();
            (
                snapshots,
                store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
                debts,
            )
        };
        let committed = snapshot().await;
        let exact_snapshot = if let Some(original) = original_command.as_ref() {
            let snapshot = prepared_terminal_commit_tests::TerminalSnapshot::read(
                &database, &store, &parent.id,
            )
            .await;
            snapshot.assert_outcome(&events_before, &ctx, rollback);
            prepared_terminal_commit_tests::assert_settled_first_command(
                &database,
                &store,
                original,
                startup.as_ref().unwrap().lease.op_fence,
                rollback,
            )
            .await;
            Some(snapshot)
        } else {
            None
        };
        let fresh = MongoSandboxStore::open(client, &name).await.unwrap();
        let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60));
        if let Some((loss, _)) = reply_loss {
            loss.clear_commits();
        }
        let replay = publish(&fresh, &ctx, &later).await;
        assert_eq!(replay.unwrap(), Confirmed::Replayed(()));
        if let Some((loss, _)) = reply_loss {
            loss.assert_no_commit();
        }
        assert_eq!(snapshot().await, committed);
        if let Some(exact) = exact_snapshot {
            assert_eq!(
                prepared_terminal_commit_tests::TerminalSnapshot::read(
                    &database, &fresh, &parent.id,
                )
                .await,
                exact
            );
        }
        database.drop().await.unwrap();
    }
}

/// A real prepared claim runs through the scoped worker into Phase R. While
/// the provider withholds finality, or answers for another authority, the
/// same operation stays fenced and nothing publishes. Once the provider
/// proves the exact Claim's compute gone, the worker itself commits Phase R.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_create_worker_waits_for_finality_then_commits_rollback() {
    Box::pin(prepared_phase_r()).await;
}

async fn prepared_phase_r() {
    use super::super::prepared_finality::{PreparedFinality, PreparedRequest};
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause};
    use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope;
    use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;
    use futures_util::TryStreamExt as _;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
    use layer2_core::sandbox::store::SandboxEventStore as _;
    use layer2_core::sandbox::{SandboxEventKind, SandboxStatus};
    use mongodb::bson::Bson;
    use mongodb::bson::{doc, Document};
    use mongodb::options::ReadConcern;

    let fixture = FencedNativeFixture::new().await;
    let database = fixture.database();
    let pools = fixture.backend().pools.clone().unwrap();
    let parent = fixture
        .store
        .claimed_prepared_create_fixture(fixture.harness().create().await)
        .await;
    // Real admission upserts the owner's admission row; this fixture claims
    // its parent directly, and the rollback terminal fences that row.
    database
        .collection::<Document>("sandbox_admissions")
        .update_one(
            doc! {"_id": parent.owner.as_str()},
            doc! {"$inc": {"fence": 1_i64}, "$setOnInsert": {"document_schema_version": 1_i64}},
        )
        .upsert(true)
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let admitted = fixture
        .store
        .stage_prepared_create_fixture(&parent, &at, true)
        .await;
    let id = parent.id.clone();
    let home = parent.lifecycle.home.as_deref().unwrap();
    let claim = home.native_pool.as_deref().unwrap().claim.clone().unwrap();
    let authority = home.receipt.as_ref().unwrap().native_authority.as_ref();
    let member = NativePoolMember::new(
        claim.sandbox_name.clone().unwrap(),
        authority.unwrap().sandbox_uid.clone(),
        Some(authority.unwrap().pvc_uid.clone()),
    );
    let lineage = fixture
        .store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    let workspace = &lineage.reserved.workspaces[0];
    let slot = &workspace.agents[0];
    let children = [
        ("workspaces", workspace.id.as_str()),
        ("worktrees", slot.worktree_id.as_str()),
        ("agents", slot.id.as_str()),
    ];
    let majority = async |collection: &str, filter: Document| {
        database
            .collection::<Document>(collection)
            .find(filter)
            .read_concern(ReadConcern::majority())
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap()
    };
    let child_rows = async || {
        let mut rows = Vec::new();
        for (collection, child) in children {
            rows.push(majority(collection, doc! {"_id": child}).await);
        }
        rows
    };
    let debts = async || {
        majority(
            cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
            doc! {"sandbox_id": id.as_str()},
        )
        .await
    };
    let staged = child_rows().await;
    let startup = fixture.store.read_rollback_startup(&parent).await.unwrap();
    // Admission alone writes the managed credential's mint guard. The fenced
    // sweeps must neither add a debt nor touch that guard.
    let admission_debts = debts().await;
    let managed = parent.credential.source.is_managed();
    assert_eq!(
        admission_debts.len(),
        usize::from(managed),
        "{admission_debts:?}"
    );
    let mint = admitted.keys().credential_issuance_key();
    let originating = i64::try_from(admitted.lease.originating_fence()).unwrap();
    for guard in &admission_debts {
        assert_eq!(
            guard.get_str("kind").ok(),
            Some("credential_revoke"),
            "{guard:?}"
        );
        assert_eq!(
            guard.get_str("status").ok(),
            Some("guard_pending"),
            "{guard:?}"
        );
        assert_eq!(
            guard.get_str("op_id").ok(),
            Some(admitted.lease.op_id.as_str())
        );
        assert_eq!(
            guard.get_i64("op_fence").ok(),
            Some(originating),
            "{guard:?}"
        );
        let payload = guard.get_document("payload").unwrap();
        assert_eq!(payload, &doc! {"mint_op_id": mint.as_str()}, "{guard:?}");
    }
    let worker = fixture.worker(NATIVE_POOL_FIXTURE_IMAGE);

    // The prepared runtime never becomes ready: the original deadline fences it.
    let bound = SystemTime::now() + Duration::from_secs(120);
    let fenced = loop {
        let current = fixture.stored(&id).await;
        let lease = current.in_flight_operation().unwrap().clone();
        if lease.phase == OpExecPhase::FencingRollback {
            break lease;
        }
        assert!(SystemTime::now() < bound, "never fenced: {current:?}");
        let result = worker.run_one(&id, SystemTime::now()).await;
        eprintln!("prepared run: {result:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let same_operation = |lease: &ActiveOpLease| {
        assert_eq!(lease.op_id, admitted.lease.op_id, "{lease:?}");
        assert_eq!(lease.op_kind, admitted.lease.op_kind, "{lease:?}");
        assert_eq!(
            lease.originating_fence(),
            admitted.lease.originating_fence()
        );
        assert_eq!(
            lease.deadline_at_ms, admitted.lease.deadline_at_ms,
            "{lease:?}"
        );
    };
    same_operation(&fenced);
    let events_of = async || fixture.store.sandbox_events(&id, 0, 200).await.unwrap();
    let failed_count = |events: &[layer2_core::sandbox::SandboxEvent]| {
        events
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::Failed { .. }))
            .count()
    };
    let active_count = |events: &[layer2_core::sandbox::SandboxEvent]| {
        events
            .iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        to: SandboxStatus::Active,
                        ..
                    }
                )
            })
            .count()
    };
    // The provider's member matches by name and UID. Only the post-finality
    // checkpoint comparison can notice it proved a different PVC record.
    let phases = fixture.store.sandbox_phases("provisioning");
    let now_ms = phases.server_time_ms().await.unwrap();
    assert_eq!(
        database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {
                    "_id": id.as_str(),
                    "op_lease.op_fence": i64::try_from(fenced.op_fence).unwrap(),
                },
                doc! {"$set": {"op_lease.lease_until_ms": now_ms - 1}},
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    let expired = fixture
        .store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(rollback) = phases
        .claim_expired_operation(&expired, &expired.lease.owner_member, expired.owner_epoch)
        .await
        .unwrap()
    else {
        panic!("the rollback fixture must hold a live claim before checking the checkpoint");
    };
    same_operation(&rollback.lease);
    assert_eq!(rollback.lease.op_fence, fenced.op_fence + 1);
    pools.prepared.set(PreparedFinality::ReplacedCheckpoint);
    let requested = pools.prepared.requests().len();
    let proof = Box::pin(retained_fixture_scope(
        &fixture.store,
        &rollback,
        "fixture-version",
        worker.fence_prepared_create(&fixture.store, &rollback),
    ))
    .await
    .unwrap();
    assert!(proof.is_none());
    let observed = pools.prepared.requests().split_off(requested);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].mode, PreparedFinality::ReplacedCheckpoint);
    assert_eq!(observed[0].answered_matching, Some(true));
    assert_eq!(observed[0].member, member);
    let stored_checkpoint = fixture
        .store
        .prepared_claim_cleanup(&rollback)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        stored_checkpoint.members,
        vec![NativePoolMember::new(
            member.name.clone(),
            member.uid.clone(),
            Some("replacement-pvc".to_owned()),
        )]
    );
    assert_eq!(debts().await, admission_debts);
    assert_eq!(child_rows().await, staged);
    let events = events_of().await;
    assert_eq!((failed_count(&events), active_count(&events)), (0, 0));

    // Preserve the exact finality and checkpoint, but change the admitted
    // Agent conversation after the initial rollback read.
    const CONVERSATION: &str = "record.payload.workspaces.0.agents.0.conversation_id";
    let reservations = database.collection::<Document>("native_prepared_sandboxes");
    let (before, retained, _) = fixture
        .store
        .read_prepared_rollback(&rollback)
        .await
        .unwrap()
        .unwrap();
    let original = retained.reserved.workspaces[0].agents[0]
        .conversation_id
        .as_deref()
        .unwrap();
    let replacement = format!("{original}-replacement");
    let mut changed = retained.clone();
    changed.reserved.workspaces[0].agents[0].conversation_id = Some(replacement.clone());
    let (checkpointed, release) = pools.prepared.hold_preparation_recheck();
    let asked = pools.prepared.requests().len();
    let observe = async {
        let confirmed = tokio::time::timeout(Duration::from_secs(5), checkpointed)
            .await
            .expect("provider must record the exact checkpoint")
            .unwrap();
        assert_eq!(confirmed.members.as_slice(), std::slice::from_ref(&member));
        assert_eq!(
            reservations
                .update_one(
                    doc! {"_id": id.as_str(), CONVERSATION: original},
                    doc! {"$set": {CONVERSATION: &replacement}},
                )
                .await
                .unwrap()
                .modified_count,
            1,
        );
        release.send(()).unwrap();
        confirmed
    };
    let fence = retained_fixture_scope(&fixture.store, &rollback, "fixture-version", async {
        let proof = worker
            .fence_prepared_create(&fixture.store, &rollback)
            .await;
        crate::sandbox::worker::require_sandbox_provider_placement(&rollback).unwrap();
        proof
    });
    let (proof, confirmed) = tokio::join!(fence, observe);
    let (current, held, checkpoint) = fixture
        .store
        .read_prepared_rollback(&rollback)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current, before);
    assert!(
        held == changed,
        "the changed preparation must remain readable"
    );
    assert_eq!(checkpoint, Some(confirmed));
    assert_eq!(
        reservations
            .update_one(
                doc! {"_id": id.as_str(), CONVERSATION: &replacement},
                doc! {"$set": {CONVERSATION: original}},
            )
            .await
            .unwrap()
            .modified_count,
        1,
    );
    assert!(proof.unwrap().is_none());
    let observed = pools.prepared.requests().split_off(asked);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].mode, PreparedFinality::RecheckPreparation);
    assert_eq!(observed[0].answered_matching, Some(true));
    assert_eq!(observed[0].member, member);
    assert_eq!(debts().await, admission_debts);
    assert_eq!(child_rows().await, staged);
    assert_eq!(events_of().await, events);

    for mode in [
        PreparedFinality::Withheld,
        PreparedFinality::Mismatched,
        PreparedFinality::ReplacedMember,
    ] {
        pools.prepared.set(mode);
        for _ in 0..2 {
            let asked = pools.prepared.requests().len();
            let result = worker.run_one(&id, SystemTime::now()).await;
            eprintln!("{mode:?} sweep: {result:?}");
            // This sweep reached the provider with the exact admitted request,
            // and its answer was the one this mode gives.
            let reached = pools.prepared.requests().split_off(asked);
            assert!(
                !reached.is_empty(),
                "{mode:?} sweep never reached the provider"
            );
            // A sweep that reclaims a lapsed lease advances the write fence,
            // so each request carries its own sweep's current fence.
            let swept = fixture.stored(&id).await;
            let swept = swept.in_flight_operation().unwrap().op_fence;
            for request in &reached {
                assert_eq!(request.mode, mode, "{request:?}");
                let fence = request.rollback.write_fence;
                assert_eq!(fence, swept, "{request:?}");
                assert!((fenced.op_fence..=swept).contains(&fence), "{request:?}");
                // The replacement receipt echoes the same rollback authority but
                // does not prove finality for the admitted member.
                let expected = match mode {
                    PreparedFinality::Withheld => None,
                    PreparedFinality::Mismatched => Some(false),
                    PreparedFinality::ReplacedMember => Some(true),
                    PreparedFinality::ReplacedCheckpoint
                    | PreparedFinality::RecheckPreparation
                    | PreparedFinality::Final => unreachable!(),
                };
                assert_eq!(request.answered_matching, expected, "{request:?}");
            }
            let row = majority("sandboxes", doc! {"_id": id.as_str()}).await;
            assert_eq!(
                row[0].get_str("status").ok(),
                Some("provisioning"),
                "{row:?}"
            );
            let current = fixture.stored(&id).await;
            let lease = current.in_flight_operation().unwrap();
            assert_eq!(lease.phase, OpExecPhase::FencingRollback, "{mode:?}");
            same_operation(lease);
            assert!(current.failure.is_none(), "{current:?}");
            let events = events_of().await;
            assert_eq!((failed_count(&events), active_count(&events)), (0, 0));
            assert_eq!(debts().await, admission_debts, "{mode:?}");
            assert_eq!(child_rows().await, staged, "{mode:?}");
            assert!(!row[0].contains_key("op_terminal_result"), "{mode:?}");
        }
    }

    pools.prepared.set(PreparedFinality::Final);
    let bound = SystemTime::now() + Duration::from_secs(60);
    while fixture.stored(&id).await.status != SandboxStatus::Failed {
        assert!(
            SystemTime::now() < bound,
            "the worker never committed Phase R"
        );
        let result = worker.run_one(&id, SystemTime::now()).await;
        eprintln!("final sweep: {result:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let row = majority("sandboxes", doc! {"_id": id.as_str()})
        .await
        .remove(0);
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    same_operation(&lease);
    let fence = i64::try_from(lease.op_fence).unwrap();
    let terminal = row.get_document("op_terminal_result").unwrap();
    assert_eq!(terminal.get_i64("op_fence").ok(), Some(fence), "{row:?}");
    let phase = mongodb::bson::serialize_to_bson(&OpExecPhase::FencingRollback).unwrap();
    assert_eq!(row.get("op_committed_phase"), Some(&phase), "{row:?}");
    let cause = mongodb::bson::serialize_to_bson(&RollbackCause::Deadline).unwrap();
    assert_eq!(row.get("op_rollback_cause"), Some(&cause), "{row:?}");
    let requests = pools.prepared.requests();
    let proof = row.get_document("op_rollback_proof").unwrap();
    assert_eq!(proof.get_str("kind").ok(), Some("allocation"), "{proof:?}");
    let surviving = proof.get("surviving_pods");
    assert!(
        matches!(surviving, Some(Bson::Int32(0) | Bson::Int64(0))),
        "{proof:?}"
    );
    assert_eq!(proof.get_bool("late_requests_fenced").ok(), Some(true));
    assert_eq!(proof.get_bool("inventory_complete").ok(), Some(true));
    // The proof authority is the admitted operation's quiescence action and
    // generation, held by the exact lease and epoch that committed Phase R
    // and named in the provider request that proved finality.
    let int = |value: Option<&Bson>| match value {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    };
    let signed = |value: u64| Some(i64::try_from(value).unwrap());
    let proved = proof.get_document("authority").unwrap();
    let key = admitted.quiescence_key();
    let asked = &requests.last().unwrap().rollback;
    assert_eq!(asked.action_key, key.as_str());
    assert_eq!(
        proved.get_str("action_key").ok(),
        Some(key.as_str()),
        "{proved:?}"
    );
    let generation = int(proved.get("runtime_generation"));
    assert_eq!(
        generation,
        signed(admitted.runtime_generation),
        "{proved:?}"
    );
    let owner = proved.get_str("owner_member").ok();
    assert_eq!(owner, Some(lease.owner_member.as_str()), "{proved:?}");
    assert_eq!(owner, Some(asked.owner_member.as_str()), "{proved:?}");
    let epoch = int(proved.get("owner_epoch"));
    assert_eq!(epoch, int(row.get("owner_epoch")), "{proved:?}");
    assert_eq!(epoch, signed(asked.owner_epoch), "{proved:?}");
    let target = mongodb::bson::serialize_to_bson(&admitted.quiescence_target).unwrap();
    assert_eq!(proof.get("target"), Some(&target), "{proof:?}");
    let checkpoint = row.get_document("op_prepared_claim_cleanup").unwrap();
    let checkpoint: NativePoolCleanup =
        mongodb::bson::deserialize_from_document(checkpoint.clone()).unwrap();
    assert_eq!(checkpoint.claim.as_ref(), Some(&claim));
    assert_eq!(checkpoint.members, vec![member.clone()]);
    for transient in ["op_retry_at_ms", "op_attempt"] {
        assert!(!row.contains_key(transient), "{transient}: {row:?}");
    }
    let work = row
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap();
    assert!(
        matches!(work.get("lease"), None | Some(Bson::Null)),
        "{work:?}"
    );
    assert_eq!(
        row.get_bool("owner_slot_released").ok(),
        Some(true),
        "{row:?}"
    );
    let failed = fixture.stored(&id).await;
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "sandbox_create_timeout"
    );
    assert!(failed.runtime.is_none(), "{failed:?}");
    let native = failed
        .lifecycle
        .home
        .as_deref()
        .unwrap()
        .native_pool
        .as_deref()
        .unwrap();
    assert_eq!(native.cleanup.as_ref(), Some(&checkpoint));
    for (rows, (collection, _)) in child_rows().await.iter().zip(children) {
        let row = &rows[0];
        let record = row.get_document("record").ok();
        let status = row
            .get_str("status")
            .ok()
            .or_else(|| record.and_then(|record| record.get_str("status").ok()));
        assert_eq!(status, Some("failed"), "{collection}: {row:?}");
    }
    let events = events_of().await;
    {
        use layer2_core::sandbox::store::AgentStore;
        let child = fixture.store.get_agent(&slot.id).await.unwrap().unwrap();
        let mut expected = startup.agent.conversation.first_message.clone().unwrap();
        expected.fail_startup(failed.updated_at.clone()).unwrap();
        assert_eq!(child.conversation.first_message, Some(expected));
        assert_eq!(
            child.conversation.last_seq,
            startup.agent.conversation.last_seq + 1
        );
        assert!(child.operation_lease().is_none());
    }
    let recorded = events.iter().filter(|event| {
        matches!(&event.kind, SandboxEventKind::Failed { failure } if Some(failure) == failed.failure.as_ref())
    });
    assert_eq!(
        (
            recorded.count(),
            failed_count(&events),
            active_count(&events)
        ),
        (1, 1, 0)
    );
    let settled_debts = debts().await;
    eprintln!("settled outbox rows: {settled_debts:?}");
    let kind = |row: &Document| row.get_str("kind").unwrap_or_default().to_owned();
    let homes: Vec<_> = settled_debts
        .iter()
        .filter(|row| kind(row) == "home_storage_release")
        .collect();
    assert_eq!(homes.len(), 1, "{settled_debts:?}");
    let release = homes[0];
    assert_eq!(
        release.get_str("op_id").ok(),
        Some(admitted.lease.op_id.as_str())
    );
    assert_eq!(
        release.get_i64("op_fence").ok(),
        Some(originating),
        "{release:?}"
    );
    assert_eq!(release.get_str("sandbox_id").ok(), Some(id.as_str()));
    assert_eq!(release.get_str("resource_kind").ok(), Some("sandbox"));
    assert_eq!(release.get_str("resource_id").ok(), Some(id.as_str()));
    assert_eq!(
        release.get_str("owner_id").ok(),
        Some(parent.owner.as_str())
    );
    assert_eq!(
        release.get_str("status").ok(),
        Some("pending"),
        "{release:?}"
    );
    let payload = release.get_document("payload").unwrap();
    assert_eq!(
        payload.get_str("allocation_id").ok(),
        claim.sandbox_name.as_deref()
    );
    let member_uid = authority.unwrap().sandbox_uid.as_str();
    assert_eq!(payload.get_str("allocation_uid").ok(), Some(member_uid));
    let home_request: layer3_adapter::HomeVolumeRequest =
        mongodb::bson::deserialize_from_bson(payload.get("home").unwrap().clone()).unwrap();
    assert_eq!(home_request, home.request);
    let receipt: Option<layer3_adapter::HomeVolumeReceipt> =
        mongodb::bson::deserialize_from_bson(payload.get("receipt").unwrap().clone()).unwrap();
    assert_eq!(receipt.as_ref(), home.receipt.as_ref());
    // The credential guard stays independent of the Home release: the same
    // admission guard, now resolved by the rollback terminal. Without a
    // reserved mint the rollback settles it; a reserved mint is activated.
    let credentials: Vec<_> = settled_debts
        .iter()
        .filter(|row| kind(row) == "credential_revoke")
        .collect();
    assert_eq!(
        credentials.len(),
        admission_debts.len(),
        "{settled_debts:?}"
    );
    for (guard, admitted_guard) in credentials.iter().zip(&admission_debts) {
        assert_eq!(guard.get("_id"), admitted_guard.get("_id"), "{guard:?}");
        assert_eq!(
            guard.get_str("op_id").ok(),
            Some(admitted.lease.op_id.as_str())
        );
        assert_eq!(
            guard.get_i64("op_fence").ok(),
            Some(originating),
            "{guard:?}"
        );
        let payload = guard.get_document("payload").unwrap();
        assert_eq!(payload, &doc! {"mint_op_id": mint.as_str()}, "{guard:?}");
        let resolved = if admitted_guard.contains_key("prepared") {
            "pending"
        } else {
            "settled"
        };
        assert_eq!(guard.get_str("status").ok(), Some(resolved), "{guard:?}");
        assert!(guard.contains_key("guard_resolution"), "{guard:?}");
    }
    assert_eq!(homes.len() + credentials.len(), settled_debts.len());
    // A further sweep is inert: no second terminal, event or debt.
    let result = worker.run_one(&id, SystemTime::now()).await;
    eprintln!("after terminal: {result:?}");
    assert_eq!(debts().await, settled_debts);
    assert_eq!(events_of().await, events);
    assert_eq!(pools.prepared.requests().len(), requests.len());
    // Exactly one provider answer proved this request's Claim final, and it
    // came from the permitted cleanup, never from the earlier sweeps.
    assert!(requests.iter().any(|request| {
        request.mode == PreparedFinality::ReplacedMember && request.answered_matching == Some(true)
    }));
    let proved: Vec<_> = requests
        .iter()
        .filter(|request| {
            !matches!(
                request.mode,
                PreparedFinality::ReplacedMember
                    | PreparedFinality::ReplacedCheckpoint
                    | PreparedFinality::RecheckPreparation
            ) && request.answered_matching == Some(true)
        })
        .collect();
    assert_eq!(proved.len(), 1, "{requests:?}");
    assert_eq!(proved[0].mode, PreparedFinality::Final, "{requests:?}");
    // Every provider request named the exact claimed runtime and authority.
    for PreparedRequest {
        rollback: request,
        member: observed,
        ..
    } in &requests
    {
        assert_eq!(observed, &member);
        assert_eq!(
            request
                .original_runtime
                .as_ref()
                .map(|handle| handle.0.as_str()),
            parent
                .runtime
                .as_ref()
                .map(|binding| binding.runtime_id.as_str())
        );
        let target = request.native_claim.as_deref().unwrap();
        assert_eq!(target.recorded.as_ref(), Some(&claim));
        assert_eq!(request.allocation.operation_id, admitted.lease.op_id);
        // Each sweep wrote under its own lease: the Phase R fence, or a later
        // re-acquired one, never beyond the fence that committed.
        let fences = fenced.op_fence..=lease.op_fence;
        assert!(fences.contains(&request.write_fence), "{request:?}");
    }
    // Fences never go back, and the proof that committed Phase R was issued
    // under the committing lease's own fence.
    let fences: Vec<_> = requests.iter().map(|r| r.rollback.write_fence).collect();
    assert!(fences.is_sorted(), "{fences:?}");
    assert_eq!(proved[0].rollback.write_fence, lease.op_fence, "{fences:?}");
    fixture.finish().await;
}
