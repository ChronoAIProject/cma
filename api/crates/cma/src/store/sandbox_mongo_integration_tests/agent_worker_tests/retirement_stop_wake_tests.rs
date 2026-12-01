use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::admission_wake_test_support::CommitGate;
use futures_util::FutureExt as _;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::time::Duration;

const RETIRE_AT_MS: i64 = 1_800_000_000_000;

async fn sibling(
    store: &MongoSandboxStore,
    original: &Agent,
    tree: &Worktree,
) -> (Agent, Worktree) {
    let mut agent = original.clone();
    let mut tree = tree.clone();
    agent.id = AgentId("agt_retirement_sibling".into());
    agent.revision = 1;
    agent.creation_key = "retirement-sibling".into();
    tree.id = WorktreeId("wkt_retirement_sibling".into());
    tree.agent_id = Some(agent.id.clone());
    tree.name = "wt-2".into();
    let (path, _) = tree.path.rsplit_once('/').unwrap();
    tree.path = format!("{path}/{}", tree.name);
    agent.worktree_id = tree.id.clone();
    store.create_worktree(tree.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    (agent, tree)
}

async fn children(
    store: &MongoSandboxStore,
    agents: &[Agent],
    trees: &[Worktree],
) -> (Vec<Agent>, Vec<Worktree>) {
    let mut observed_agents = Vec::new();
    let mut observed_trees = Vec::new();
    for agent in agents {
        observed_agents.push(store.get_agent(&agent.id).await.unwrap().unwrap());
    }
    for tree in trees {
        observed_trees.push(store.get_worktree(&tree.id).await.unwrap().unwrap());
    }
    (observed_agents, observed_trees)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_seal_fences_both_children_and_wakes_only_after_commit() {
    let gate = Arc::new(CommitGate::default());
    let client = gate.client().await;
    let (_, name) = database("retirement_child_seal").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, tree, agent) = claimed_agent_work_fixture(&store, "retirement_seal").await;
    let (sibling, sibling_tree) = sibling(&store, &agent, &tree).await;
    let agents = [agent, sibling];
    let trees = [tree, sibling_tree];
    let saved = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let before = children(&store, &agents, &trees).await;

    let writer = store.clone();
    let id = saved.id.clone();
    let owner = saved.owner.clone();
    let wakes = Arc::new(AtomicU64::new(0));
    let observed = wakes.clone();
    gate.arm();
    let seal = async move {
        let request = RetireRequest {
            sandbox_id: &id,
            owner: &owner,
            op_id: "fixture-retire-children",
            member: "fixture-sealer",
            now_ms: RETIRE_AT_MS,
        };
        writer
            .seal_retirement_with_wake(&request, |sandbox, outcome| {
                assert_eq!(sandbox, &id);
                assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
                observed.fetch_add(1, Ordering::SeqCst);
            })
            .await
    };
    let observe_before_commit = async {
        tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
            .await
            .unwrap();
        let premature = wakes.load(Ordering::SeqCst);
        let parent_before_commit = store.get_sandbox(&saved.id).await.unwrap();
        let children_before_commit = children(&store, &agents, &trees).await;
        gate.release();
        (premature, parent_before_commit, children_before_commit)
    };
    let (result, (premature, parent_before_commit, children_before_commit)) =
        tokio::join!(seal, observe_before_commit);

    let RetirementOutcome::Sealed(receipt) = result.unwrap() else {
        panic!("expected one new retirement seal");
    };
    assert_eq!(premature, 0);
    assert_eq!(parent_before_commit, Some(saved.clone()));
    assert_eq!(children_before_commit, before);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);

    let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
    let after = children(&replacement, &agents, &trees).await;
    for (original, agent) in before.0.iter().zip(&after.0) {
        assert_eq!(agent.id, original.id);
        assert_eq!(agent.status, AgentStatus::Deleted);
        assert_eq!(agent.revision, original.revision + 1);
        assert_eq!(agent.conversation.active_turn, None);
        assert_eq!(agent.worktree_id, original.worktree_id);
    }
    for (original, tree) in before.1.iter().zip(&after.1) {
        assert_eq!(tree.id, original.id);
        assert_eq!(tree.status, WorktreeStatus::Removed);
    }
    let row = replacement
        .sandboxes
        .find_one(doc! {"_id": saved.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "retiring");
    assert!(row.get_bool("owner_slot_released").unwrap());
    let lease = mongodb::bson::deserialize_from_document::<ActiveOpLease>(
        row.get_document("op_lease").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.op_fence, receipt.op_fence);
    assert_eq!(lease.op_id, receipt.op_id);

    let request = RetireRequest {
        sandbox_id: &saved.id,
        owner: &saved.owner,
        op_id: &receipt.op_id,
        member: "fixture-successor",
        now_ms: RETIRE_AT_MS + 1,
    };
    let replay = replacement
        .seal_retirement_with_wake(&request, |sandbox, outcome| {
            assert_eq!(sandbox, &saved.id);
            assert_eq!(outcome, &RetirementOutcome::Replayed(receipt.clone()));
            wakes.fetch_add(1, Ordering::SeqCst);
        })
        .await
        .unwrap();
    assert_eq!(replay, RetirementOutcome::Replayed(receipt.clone()));
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
    assert_eq!(children(&replacement, &agents, &trees).await, after);
    for original in &before.0 {
        let mut stale = original.clone();
        stale.revision += 1;
        assert_eq!(
            replacement.save_agent(original.revision, stale).await,
            Err(SandboxStoreError::Conflict)
        );
        assert!(replacement
            .claim_agent_work(
                &original.id,
                "fixture-successor",
                layer2_core::now_rfc3339(),
                super::super::work_lease_deadline(),
            )
            .await
            .unwrap()
            .is_none());
    }
    let events = replacement.sandbox_events(&saved.id, 0, 10).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    to: SandboxStatus::Retiring,
                    ..
                }
            ))
            .count(),
        1
    );
    let foreign = SubjectId::new("another-owner");
    let denied = RetireRequest {
        owner: &foreign,
        ..request
    };
    assert!(matches!(
        replacement
            .seal_retirement_with_wake(&denied, |_, _| panic!("refused retirement woke"))
            .await,
        Err(SandboxStoreError::NotFound)
    ));
    assert_eq!(
        replacement
            .sandboxes
            .find_one(doc! {"_id": saved.id.as_str()})
            .await
            .unwrap(),
        Some(row)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standalone_agent_stop_does_not_wake_an_active_parent() {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::agent_ownership::{Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkPublicationLineage, AgentWorkPublicationParents};
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::AgentSlot;
    use std::time::SystemTime;

    let (client, name) = database("active_parent_stop").await;
    let member = "fixture-standalone-stop";
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = ready_conversation_fixture(&store, "active_parent_stop").await;
    let mut original = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let home = crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
        &original.id,
    );
    let runtime = original.runtime.as_mut().unwrap();
    runtime.boot_id = Some("a".repeat(32));
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    original.lifecycle.home = Some(Box::new(home));
    original.revision += 1;
    let result = store
        .sandboxes
        .update_one(
            doc! {"_id": original.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&original).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let trace = store.sandbox_events(&original.id, 0, 20).await.unwrap();
    let history = store.agent_log(&ready.id, 0, 20).await.unwrap();

    let store = store.enable_agent_ownership(member.into()).await.unwrap();
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: member.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 32,
        },
    )
    .await
    .unwrap();
    let authority = coordinator.acquire(&ready.id).await.unwrap().unwrap();
    let now = SystemTime::now();
    let timestamp = layer2_core::rfc3339_at(now);
    let scheduled = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: timestamp.clone(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(scheduled.status, AgentStatus::Stopping);
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());

    let bucket = [layer2_core::sandbox_shard_id(original.id.as_str())];
    let scope = WorkScope {
        member_instance_id: member,
        protocol: PROTOCOL_VERSION,
        buckets: &bucket,
        placement_revision: 1,
    };
    let due = store
        .due_scoped_agent_controls(&scope, now, 10, &Default::default())
        .await
        .unwrap();
    let [candidate] = due.as_slice() else {
        panic!("the only due control must be the original Stop");
    };
    assert_eq!(candidate.id, ready.id);
    let lease = authority
        .run(async {
            let claimed = store
                .claim_scoped_agent_control(&scope, candidate, now)
                .await
                .unwrap()
                .unwrap();
            let (agent, parent, workspace, tree, lease, status, owner_epoch) = claimed;
            assert_eq!(status, AgentStatus::Stopping);
            assert_eq!(owner_epoch, authority.token.epoch);
            let runtime = parent.runtime.as_ref().unwrap();
            let acknowledgement = DurableAgentControlReceipt::Stop {
                provenance: MutationProvenance {
                    originating_fence: lease.originating_fence(),
                    runtime: RuntimeIdentity {
                        sandbox_id: parent.id.to_string(),
                        generation: runtime.provision_generation.unwrap(),
                        boot_id: runtime.boot_id.clone().unwrap(),
                        home_identity: parent
                            .lifecycle
                            .home
                            .as_ref()
                            .unwrap()
                            .attachment()
                            .unwrap()
                            .identity()
                            .unwrap(),
                    },
                    workspace_id: Some(workspace.id.to_string()),
                },
                response: FencedReceipt::new(
                    lease.op_fence,
                    StopAgentReceipt {
                        rt_op_id: lease
                            .effect_keys(agent.id.as_str())
                            .supervisor_operation_key("stop_agent")
                            .to_string(),
                        slot: AgentSlot::new(agent.id.as_str()),
                        live_processes: 0,
                    },
                ),
            };
            let parents = AgentWorkPublicationParents {
                sandbox_revision: parent.revision,
                workspace_revision: workspace.revision,
                worktree_revision: tree.revision,
                lineage: AgentWorkPublicationLineage::Authorized,
            };
            assert_eq!(
                store
                    .settle_scoped_owner_stop(
                        &agent,
                        &lease,
                        &acknowledgement,
                        &parents,
                        timestamp.clone()
                    )
                    .await
                    .unwrap(),
                TransitionOutcome::Applied
            );
            assert_eq!(
                store
                    .settle_scoped_owner_stop(
                        &agent,
                        &lease,
                        &acknowledgement,
                        &parents,
                        timestamp.clone()
                    )
                    .await
                    .unwrap(),
                TransitionOutcome::Superseded
            );
            lease
        })
        .await
        .unwrap();

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let stopped = peer.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    let proof = peer
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(proof.stop.operation_id, lease.op_id);
    assert_eq!(proof.stop.originating_fence, lease.originating_fence());
    assert_eq!(proof.stop.completed_at, timestamp);
    assert_eq!(proof.worktree_id, ready.worktree_id);
    assert_eq!(
        Some(proof.conversation_id),
        ready.conversation.conversation_id
    );
    assert!(peer
        .agent_log(&ready.id, 0, 20)
        .await
        .unwrap()
        .starts_with(&history));
    assert_eq!(
        peer.get_sandbox(&original.id).await.unwrap(),
        Some(original.clone())
    );
    assert_eq!(
        peer.sandbox_events(&original.id, 0, 20).await.unwrap(),
        trace
    );
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    client.database(&name).drop().await.unwrap();
}
