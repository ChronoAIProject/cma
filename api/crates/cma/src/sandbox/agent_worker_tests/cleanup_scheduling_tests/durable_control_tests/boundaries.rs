use super::*;

pub(super) async fn reject_wrong_delete_authority(
    fixture: &super::ScopedDeleteFixture,
    deleting: &Agent,
) {
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer3_adapter::wire::v4::{
        MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest,
        PurgeAgentSlotResponse, RuntimeIdentity, WorktreeTarget,
    };
    let harness = &fixture.harness;
    let lease = fixture.lease(&deleting.id).await;
    let status = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    let worktree = harness
        .store
        .get_worktree(&deleting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let rt_op_id = lease
        .effect_keys(deleting.id.as_str())
        .supervisor_operation_key("purge_agent_slot")
        .to_string();
    let slot = layer3_adapter::AgentSlot::new(deleting.id.as_str());
    let request = PurgeAgentSlotRequest::new_v4(
        lease.op_fence,
        PurgeAgentSlotPayload {
            rt_op_id: rt_op_id.clone(),
            slot: slot.clone(),
            worktree: Some(WorktreeTarget {
                workspace: harness.workspace.name.clone(),
                name: worktree.name.clone(),
            }),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: status.sandbox_id,
                generation: status.generation,
                home_identity: status.home_identity,
                boot_id: status.boot_id,
            },
            workspace_id: Some(deleting.workspace_id.to_string()),
        },
    );
    let wrong =
        PurgeAgentSlotResponse::new(lease.op_fence + 1, PurgeAgentSlotReceipt { rt_op_id, slot });
    assert_eq!(
        harness
            .store
            .finish_active_agent_delete(
                deleting,
                &lease,
                &request,
                &wrong,
                &layer2_core::now_rfc3339(),
            )
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(harness.stored(&deleting.id).await, *deleting);
    assert_eq!(
        harness.store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    assert!(!fixture
        .row(&deleting.id)
        .await
        .contains_key("agent_delete_finality"));
}

pub(super) async fn assert_delete_route_debt(
    store: &MongoSandboxStore,
    agent: &Agent,
    debt: &mongodb::bson::Document,
) {
    use layer2_core::sandbox::binding::{BindingState, BindingStore as _};

    assert_eq!(debt.get_str("resource_id").ok(), Some(agent.id.as_str()));
    assert_eq!(debt.get_str("owner_id").ok(), Some(agent.owner.as_str()));
    let targets = debt
        .get_document("payload")
        .unwrap()
        .get_array("targets")
        .unwrap();
    assert_eq!(targets.len(), 1);
    let target = targets[0].as_document().unwrap();
    assert_eq!(target.get_str("binding_id").ok(), Some("target"));
    assert_eq!(target.get_str("channel_id").ok(), Some("channel-target"));
    assert_eq!(
        target.get_str("connection_ref").ok(),
        Some("fixture-shared-connection")
    );
    assert_eq!(target.get_i64("version").ok(), Some(7));
    assert_eq!(
        store.binding("target").await.unwrap().unwrap().state,
        BindingState::Retired
    );
    assert_eq!(
        store.binding("sibling").await.unwrap().unwrap().state,
        BindingState::Ready
    );
}

pub(super) async fn assert_active_delete_finality(
    fixture: &super::ScopedDeleteFixture,
    agent: &Agent,
    sibling: &Agent,
) {
    use layer3_adapter::wire::v4::PurgeAgentSlotResponse;

    let row = fixture.row(&agent.id).await;
    let lease = fixture.lease(&agent.id).await;
    let response: PurgeAgentSlotResponse = mongodb::bson::deserialize_from_document(
        row.get_document("agent_delete_finality").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(response.authority_fence, lease.op_fence);
    assert_eq!(response.receipt.slot.as_str(), agent.id.as_str());
    assert_eq!(
        response.receipt.rt_op_id,
        lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("purge_agent_slot")
            .as_str(),
    );
    let harness = &fixture.harness;
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    let deleted_slot = AgentSlot::new(agent.id.as_str());
    let sibling_slot = AgentSlot::new(sibling.id.as_str());
    assert!(!snapshot.agents.contains_key(&deleted_slot));
    assert!(!snapshot.homes.contains_key(&deleted_slot));
    assert!(snapshot.agents.contains_key(&sibling_slot));
    assert!(snapshot.homes.contains_key(&sibling_slot));
    assert_eq!(snapshot.worktrees.len(), 1);
}

pub(super) async fn assert_paused_tombstones(
    fixture: &super::ScopedDeleteFixture,
    agent: &Agent,
    home: &str,
) {
    use mongodb::bson::Document;
    let parent = fixture
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": agent.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let tombstones = parent.get_array("pending_dir_tombstones").unwrap();
    assert_eq!(tombstones.len(), 2);
    let worktree = fixture
        .harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let agent_row = fixture.row(&agent.id).await;
    let materialization_key = agent_row
        .get_document("startup_ready_receipt")
        .and_then(|witness| witness.get_document("proof"))
        .and_then(|proof| proof.get_str("effect_key"))
        .unwrap();
    for (incarnation, path) in [
        (
            agent.id.as_str(),
            format!("/home/cma/.cma/agents/{}/home", agent.id),
        ),
        (materialization_key, worktree.path),
    ] {
        assert!(tombstones.iter().any(|row| {
            let row = row.as_document().unwrap();
            row.get_str("home_identity").ok() == Some(home)
                && row.get_str("incarnation_id").ok() == Some(incarnation)
                && row.get_str("path").ok() == Some(path.as_str())
        }));
    }
}

pub(super) async fn seed_delete_route(
    fixture: &super::ScopedDeleteFixture,
    agent: &Agent,
    binding_id: &str,
) {
    use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
    use layer2_core::sandbox::binding::{
        map_profile, BindingConversation, BindingState, BindingWork, ExistingBindingAgent,
        ProviderBinding,
    };

    let profile = json!({
        "schema_version": 1,
        "metadata": {
            "name": "delete-route-fixture",
            "owner": {"kind": "human", "subject": agent.owner.as_str()},
            "provider": "registered"
        },
        "model": {
            "access": "managed", "service": AgentProvider::default().connection_services().managed,
            "api_type": "supported", "model": "test", "thinking_effort": "medium"
        },
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {
            "size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "project"}
        }
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &digest,
        AgentProvider::default(),
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8000,
            min_memory_mib: 512,
            max_memory_mib: 16384,
        },
    )
    .unwrap();
    let now = layer2_core::now_rfc3339();
    let mut binding = ProviderBinding::new(
        binding_id.into(),
        SubjectId::new("fixture-manager"),
        plan,
        content_digest(&binding_id).unwrap(),
        now.clone(),
    )
    .unwrap();
    binding.sandbox_id = agent.sandbox_id.clone();
    binding.workspace_id = agent.workspace_id.clone();
    binding.existing_agent = Some(ExistingBindingAgent {
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
    });
    binding.level = 1;
    binding.state = BindingState::Ready;
    binding.work = BindingWork::Idle;
    let conversation = BindingConversation::new(&binding, "fixture-route".into(), now).unwrap();
    fixture
        .harness
        .store
        .seed_agent_delete_binding(&binding, &conversation)
        .await
        .unwrap();
    let bot_id = format!("bot-{binding_id}");
    fixture
        .database
        .collection::<mongodb::bson::Document>("bots")
        .insert_one(doc! {
            "_id": &bot_id, "owner": agent.owner.as_str(), "revision": 1i64, "deleted": false,
            "bot": {
                "bot_id": &bot_id, "owner": agent.owner.as_str(), "revision": 1i64, "state": "active",
                "request": {"connection_ref": "fixture-shared-connection"},
                "resources": {"channel": {
                    "channel_id": format!("channel-{binding_id}"), "binding_id": binding_id, "version": 7i64,
                }},
            },
        })
        .await
        .unwrap();
}

pub(super) async fn seed_paused_delete_parent(
    fixture: &super::ScopedDeleteFixture,
    agent: &Agent,
) -> String {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::{serialize_to_bson, Bson, Document};

    let sandbox = fixture
        .harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let identity = home.identity().unwrap();
    let lease = ActiveOpLease::successor(
        None,
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    fixture
        .harness
        .adapter
        .teardown(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(
        fixture.database.collection::<Document>("sandboxes").update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": {
                "status": "paused", "runtime_version": Bson::Null, "record.status": "paused",
                "record.runtime": Bson::Null,
                "op_lease": serialize_to_bson(&lease).unwrap(),
                "record.lifecycle.home_recovery": {
                    "home_identity": &identity,
                    "source_generation": i64::try_from(sandbox.lifecycle.runtime_generation_high_water).unwrap(),
                },
            }},
        ).await.unwrap().matched_count,
        1,
    );
    assert_eq!(
        fixture
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": agent.id.as_str(), "status": "ready"},
                doc! {"$set": {"status": "paused", "record.status": "paused"}},
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    identity
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn segmented_controls_admit_directly_with_ownership_effect_fencing() {
    for deleting in [false, true] {
        let f = Fixture::with_modes(deleting, true, true, Some("owner")).await;
        TransportAuthority::revoke(f.authority.as_ref());
        for ingress in [f.owner, 1 - f.owner] {
            let result = f
                .request("segmented_cancelled_live_lease", ingress, 202, None)
                .await;
            assert_eq!(result["log_format"], "segmented_v1");
        }
        f.assert_pending_while_cancelled("segmented_cancelled_live_lease")
            .await;
        f.replicas[f.owner]
            .coordinator
            .handoff(&f.authority, f.authority.revoke_transports())
            .await
            .unwrap();
        f.acquire_successor_for_worker().await;
        f.complete().await;
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn real_authentication_authorization_and_forged_proof_cannot_admit_controls() {
    for deleting in [false, true] {
        // Public access rejects attempts to route these direct durable controls
        // before peer-proof validation. Stop's suffix is unsupported (405);
        // Delete has no runtime suffix and fails the path boundary (403).
        for (identity, proof, status) in [
            (None, None, 401),
            (Some("outsider"), None, 404),
            (
                Some("owner"),
                Some("forged"),
                if deleting { 403 } else { 405 },
            ),
        ] {
            let f = Fixture::with_modes(deleting, false, true, identity).await;
            for ingress in [f.owner, 1 - f.owner] {
                let url = format!(
                    "{}/api/v1/agents/{}{}",
                    f.replicas[ingress].address,
                    f.agent.id,
                    if deleting { "" } else { "/stop" }
                );
                let mut request = reqwest::Client::new()
                    .request(
                        if deleting {
                            Method::DELETE
                        } else {
                            Method::POST
                        },
                        url,
                    )
                    .header("content-type", "application/json")
                    .header("idempotency-key", uuid::Uuid::new_v4().to_string())
                    .body("{}");
                if let Some(proof) = proof {
                    request = request.header("x-cma-agent-manager-relay", proof);
                }
                let response = request.send().await.unwrap();
                let actual = response.status().as_u16();
                assert_eq!(actual, status, "{}", response.text().await.unwrap());
                assert_eq!(f.h.stored(&f.agent.id).await.revision, f.agent.revision);
                assert!(f.control_receipt().await.is_none());
            }
            f.close().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn wrong_receiver_ack_keeps_custody_and_late_exact_ack_cannot_release_successor() {
    let f = Fixture::new(false).await;
    let (receiver, ack, server) = receiver(&f.authority).await;
    f.request("wrong_ack_pending", 1 - f.owner, 202, None).await;
    ack.store(true, Ordering::SeqCst);
    receiver.wrong_ack.store(true, Ordering::SeqCst);
    assert!(f.replicas[f.owner]
        .coordinator
        .handoff(&f.authority, f.authority.revoke_transports())
        .await
        .is_err());
    assert_eq!(
        f.ownership.owner(&f.agent.id).await.unwrap().unwrap().token,
        f.authority.token
    );
    f.assert_pending_while_cancelled("wrong_ack_pending").await;
    receiver.wrong_ack.store(false, Ordering::SeqCst);
    f.replicas[f.owner]
        .coordinator
        .handoff(&f.authority, f.authority.revoke_transports())
        .await
        .unwrap();
    f.acquire_successor_for_worker().await;
    let successor = f.ownership.owner(&f.agent.id).await.unwrap().unwrap().token;
    f.replicas[f.owner]
        .coordinator
        .handoff(&f.authority, f.authority.revoke_transports())
        .await
        .unwrap();
    assert_eq!(
        f.ownership.owner(&f.agent.id).await.unwrap().unwrap().token,
        successor
    );
    f.complete().await;
    server.abort();
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn non_owner_stop_admission_does_not_claim_remote_attachment_termination() {
    let f = Fixture::new(false).await;
    let target = Harness::target(&f.agent);
    assert!(f.h.registry.resolve(&target).is_some());
    let before = f.h.backend.requests().await.len();
    f.request("non_owner_stop_remote_attachment", 1 - f.owner, 202, None)
        .await;
    // The public Stop fence ran on the ingress-local empty registry. The
    // remote owner's attachment remains until its valid worker executes.
    assert!(f.h.registry.resolve(&target).is_some());
    assert!(f
        .h
        .registry
        .owned_target_is_recording(&target, &f.authority.token));
    assert_eq!(f.h.backend.requests().await.len(), before);
    let pending = f.h.stored(&f.agent.id).await;
    assert_eq!(pending.status, AgentStatus::Stopping);
    assert_eq!(
        pending.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StopAgent),
    );
    f.complete().await;
    assert!(f.h.registry.resolve(&target).is_none());
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5_stop_first_prompt_restart_without_conflict() {
    super::receiver_fixture::exercise_c5_stop_first_prompt_restart_without_conflict().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5_restart_45s_late_open_cannot_publish() {
    crate::sandbox::agent_worker_tests::cleanup_cases::exercise_c5_restart_45s_late_open_cannot_publish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_and_delete_before_startup_skip_every_runtime_agent_resource() {
    crate::sandbox::agent_worker_tests::cleanup_cases::exercise_stop_and_delete_before_startup_skip_every_runtime_agent_resource().await;
}
