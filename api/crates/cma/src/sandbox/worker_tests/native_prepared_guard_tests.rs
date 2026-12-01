use super::*;
use crate::sandbox::native_prepared::{complete_step, prepare_step_with_proof};
use crate::store::native_prepared::NativePreparedWorkspaceProof;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;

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
    let mut other = response;
    other.receipt.resources.home.push_str("-other");
    assert!(verify_prepared_create_receipt(&successor, &other, &branch).is_err());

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
    for state in [WarmSandboxState::Preparing, WarmSandboxState::Installing] {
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
    for state in [WarmSandboxState::Preparing, WarmSandboxState::Installing] {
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
        (WarmSandboxState::Installing, 0),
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_terminal_replays_only_the_original_child_operations() {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, RollbackCause,
        TimeoutPersistence,
    };
    use crate::sandbox::worker::native_create::{CreateRollbackReceipt, PreparedCreateReceipt};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::wire::v4::{
        PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    };
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    for rollback in [false, true] {
        let name = format!("cma_b2_prepared_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let parent = store
            .claimed_prepared_create_fixture(harness.create().await)
            .await;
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
        let success = || PreparedCreateReceipt {
            parent: parent.clone(),
            lineage: lineage.clone(),
            credential: authority.clone(),
            resources: PrepareAgentResourcesResponse::new(
                ctx.lease.op_fence,
                PrepareAgentResourcesReceipt {
                    rt_op_id: ctx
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
        let proof = || {
            QuiescenceProof::confirm(
                &ctx,
                QuiescenceEvidence::Allocation {
                    authority: QuiescenceAuthority {
                        action_key: ctx.quiescence_key().to_string(),
                        runtime_generation: ctx.runtime_generation,
                        owner_member: ctx.lease.owner_member.clone(),
                        owner_epoch: ctx.owner_epoch,
                    },
                    target: ctx.quiescence_target.clone(),
                    late_requests_fenced: true,
                    inventory_complete: true,
                    surviving_pods: 0,
                },
            )
            .unwrap()
        };
        let startup = if rollback {
            Some(store.read_rollback_startup(&parent).await.unwrap())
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
            let rejected = if rollback {
                store
                    .commit_create_rollback(
                        &ctx,
                        proof(),
                        RollbackCause::EffectRefused,
                        failed(),
                        &at,
                    )
                    .await
            } else {
                store
                    .commit_prepared_create(&ctx, &custody, success(), &at)
                    .await
            };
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
        let applied = if rollback {
            store
                .commit_create_rollback(&ctx, proof(), RollbackCause::EffectRefused, failed(), &at)
                .await
        } else {
            store
                .commit_prepared_create(&ctx, &custody, success(), &at)
                .await
        };
        assert_eq!(applied.unwrap(), Confirmed::Applied(()));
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
                .collection::<Document>(cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS)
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
        let fresh = MongoSandboxStore::open(&client, &name).await.unwrap();
        let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60));
        let replay = if rollback {
            fresh
                .commit_create_rollback(
                    &ctx,
                    proof(),
                    RollbackCause::EffectRefused,
                    failed(),
                    &later,
                )
                .await
        } else {
            fresh
                .commit_prepared_create(&ctx, &custody, success(), &later)
                .await
        };
        assert_eq!(replay.unwrap(), Confirmed::Replayed(()));
        assert_eq!(snapshot().await, committed);
        database.drop().await.unwrap();
    }
}
