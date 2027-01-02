use super::*;
use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::{
    fill_normal_capacity, fingerprint,
};
use layer2_core::agent_ownership::{
    Authority, OwnershipToken, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use std::time::{Duration, SystemTime};

mod failure_prefix_tests;
mod retry_tests;
mod telemetry_tests;
mod terminal_boundary_tests;
mod terminal_overflow_tests;
mod terminal_tests;
mod terminal_transaction_tests;

pub(in crate::store) struct ScopedControl {
    pub(in crate::store) authority: Arc<Authority>,
    candidate: ScopedCandidate<AgentId>,
}

impl ScopedControl {
    pub(in crate::store) fn new(agent: &Agent) -> Self {
        Self {
            authority: Authority::new(
                OwnershipToken {
                    agent_id: agent.id.clone(),
                    instance_id: "worker".into(),
                    epoch: 1,
                    protocol: PROTOCOL_VERSION,
                },
                tokio::time::Instant::now() + Duration::from_secs(120),
            ),
            candidate: ScopedCandidate {
                id: agent.id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
                placement_revision: 1,
            },
        }
    }

    pub(in crate::store) async fn claim(
        &self,
        store: &MongoSandboxStore,
        now: SystemTime,
    ) -> (Agent, Sandbox, Workspace, Worktree, ActiveOpLease) {
        let buckets = [self.candidate.shard_id];
        let scope = WorkScope {
            member_instance_id: &self.authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: self.candidate.placement_revision,
        };
        let (agent, parent, workspace, tree, lease, status, epoch) = self
            .authority
            .run(store.claim_scoped_agent_control(&scope, &self.candidate, now))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(agent.status, status);
        assert_eq!(epoch, self.authority.token.epoch);
        (agent, parent, workspace, tree, lease)
    }
}

async fn retain_native_home(store: &MongoSandboxStore, agent: &Agent) {
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let home =
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&parent.id);
    let runtime = parent
        .runtime
        .get_or_insert_with(|| layer2_core::sandbox::RuntimeBinding {
            boot_id: None,
            runtime_id: String::new(),
            runtime_version: String::new(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        });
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
    parent.lifecycle.runtime_generation_high_water = parent
        .lifecycle
        .runtime_generation_high_water
        .max(runtime.provision_generation.unwrap());
    parent.lifecycle.home = Some(Box::new(home));
    parent.revision += 1;
    let updated = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
}

fn control_provenance(
    parent: &Sandbox,
    workspace: &Workspace,
    lease: &ActiveOpLease,
) -> layer3_adapter::wire::v4::MutationProvenance {
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
    let runtime = parent.runtime.as_ref().unwrap();
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: home.identity().unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(workspace.id.to_string()),
    }
}

pub(in crate::store) async fn settle_stop(
    store: &MongoSandboxStore,
    control: &ScopedControl,
    claim: &(Agent, Sandbox, Workspace, Worktree, ActiveOpLease),
) {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::store::{AgentWorkPublicationLineage, AgentWorkPublicationParents};
    use layer3_adapter::{wire::v4::StopAgentReceipt, wire::FencedReceipt, AgentSlot};

    let (agent, parent, workspace, tree, lease) = claim;
    let parents = AgentWorkPublicationParents {
        sandbox_revision: parent.revision,
        workspace_revision: workspace.revision,
        worktree_revision: tree.revision,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent");
    let stop = |fence| DurableAgentControlReceipt::Stop {
        provenance: control_provenance(parent, workspace, lease),
        response: FencedReceipt::new(
            fence,
            StopAgentReceipt {
                rt_op_id: effect.to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    };
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        control
            .authority
            .run(store.settle_scoped_owner_stop(
                agent,
                lease,
                &stop(lease.op_fence + 1),
                &parents,
                at.clone()
            ))
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(agent)
    );
    assert_eq!(
        control
            .authority
            .run(store.settle_scoped_owner_stop(agent, lease, &stop(lease.op_fence), &parents, at))
            .await
            .unwrap()
            .unwrap(),
        TransitionOutcome::Applied
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_log_count_capacity_keeps_stop_and_delete_reachable() {
    verify_full_log_cleanup(false, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_log_byte_capacity_keeps_stop_and_delete_reachable() {
    verify_full_log_cleanup(true, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn deletion_count_ceiling_accepts_exactly_and_refuses_one_over() {
    for over in [false, true] {
        verify_full_log_cleanup(false, Some(over)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn deletion_byte_ceiling_accepts_exactly_and_refuses_one_over() {
    for over in [false, true] {
        verify_full_log_cleanup(true, Some(over)).await;
    }
}

pub(in crate::store) async fn verify_full_log_cleanup(bytes: bool, boundary: Option<bool>) {
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    let (client, name) = database(if bytes {
        "capacity_bytes"
    } else {
        "capacity_count"
    })
    .await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = ready_conversation_fixture(&store, "full_log_cleanup").await;
    retain_native_home(&store, &agent).await;
    let agent = fill_normal_capacity(&store, agent, bytes).await;
    let original_head = agent.conversation.last_seq;
    let original_history = fingerprint(&store, &agent.id, original_head).await;
    for _ in 0..2 {
        assert_eq!(
            store
                .append_agent_log(
                    &agent.id,
                    layer2_core::now_rfc3339(),
                    AgentLogKind::ConversationGap { frames: 1 },
                )
                .await,
            Err(SandboxStoreError::AgentLogCapacityExceeded)
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
    }

    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let control = ScopedControl::new(&agent);
    let stop = control.claim(&store, SystemTime::now()).await;
    assert_eq!(stop.4.op_kind, MajorOpKind::StopAgent);
    settle_stop(&store, &control, &stop).await;

    let mut stopped = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    let mut expected = agent.conversation.clone();
    expected.last_seq += 1;
    assert_eq!(stopped.conversation, expected);
    let tail = store.agent_log(&agent.id, original_head, 2).await.unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].seq, expected.last_seq);
    assert_eq!(
        tail[0].kind,
        AgentLogKind::Stopped {
            reason: "owner".into(),
        }
    );
    assert_eq!(
        store
            .read_owner_stop_acknowledgement(&stopped)
            .await
            .unwrap()
            .unwrap()
            .stop
            .originating_fence,
        stop.4.originating_fence()
    );

    let final_count = 10_128;
    if let Some(over) = boundary {
        let pending_bytes = log_document(&AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: final_count,
            appended_at: NOW.into(),
            kind: AgentLogKind::Deleted,
        })
        .unwrap()
        .to_vec()
        .unwrap()
        .len();
        stopped = crate::store::sandbox_mongo_integration_tests::capacity_fixtures::fill_to(
            &store,
            stopped,
            (!bytes).then_some(final_count - 1 + u64::from(over)),
            bytes.then_some(
                crate::store::agent_log_integrity::PHYSICAL_AGENT_LOG_BYTES - pending_bytes
                    + usize::from(over),
            ),
        )
        .await;
    }
    store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let deletion = control.claim(&store, SystemTime::now()).await;
    let result = settle_delete(&store, &control, &deletion).await;
    let (deleting, _, _, tree, _) = deletion;
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        fingerprint(&reopened, &agent.id, original_head).await,
        original_history
    );
    if boundary == Some(true) {
        assert_eq!(result, Err(SandboxStoreError::AgentLogCapacityExceeded));
        assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(deleting));
        assert_eq!(reopened.get_worktree(&tree.id).await.unwrap(), Some(tree));
    } else {
        assert_eq!(result.unwrap(), TransitionOutcome::Applied);
        let deleted = reopened.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.work.is_settled());
        assert_eq!(
            deleted.conversation.last_seq,
            deleting.conversation.last_seq + 1
        );
        assert_eq!(
            reopened
                .get_worktree(&tree.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorktreeStatus::Removed
        );
        let tail = reopened
            .agent_log(&agent.id, deleting.conversation.last_seq, 2)
            .await
            .unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].kind, AgentLogKind::Deleted);
        if boundary == Some(false) && bytes {
            use futures_util::TryStreamExt as _;
            let mut rows = reopened
                .agent_log
                .find(doc! {"agent_id":agent.id.as_str()})
                .await
                .unwrap();
            let mut total = 0;
            while let Some(row) = rows.try_next().await.unwrap() {
                total += row.to_vec().unwrap().len();
            }
            assert_eq!(
                total,
                crate::store::agent_log_integrity::PHYSICAL_AGENT_LOG_BYTES
            );
        }
        if boundary == Some(false) && !bytes {
            assert_eq!(deleted.conversation.last_seq, final_count);
        }
        let buckets = [control.candidate.shard_id];
        let scope = WorkScope {
            member_instance_id: &control.authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: control.candidate.placement_revision,
        };
        assert!(reopened
            .due_scoped_agent_controls(&scope, SystemTime::now(), 10, &Default::default())
            .await
            .unwrap()
            .is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

pub(in crate::store) async fn settle_delete(
    store: &MongoSandboxStore,
    control: &ScopedControl,
    claim: &(Agent, Sandbox, Workspace, Worktree, ActiveOpLease),
) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
    use layer3_adapter::wire::v4::{
        PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest,
        PurgeAgentSlotResponse, WorktreeTarget,
    };

    let (deleting, parent, workspace, tree, lease) = claim;
    let terminal_at = layer2_core::now_rfc3339();
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    let effect_key = lease
        .effect_keys(deleting.id.as_str())
        .supervisor_operation_key("purge_agent_slot")
        .to_string();
    let slot = layer3_adapter::AgentSlot::new(deleting.id.as_str());
    let request = PurgeAgentSlotRequest::new_v4(
        lease.op_fence,
        PurgeAgentSlotPayload {
            rt_op_id: effect_key.clone(),
            slot: slot.clone(),
            worktree: Some(WorktreeTarget {
                workspace: workspace.name.clone(),
                name: tree.name.clone(),
            }),
        },
        control_provenance(parent, workspace, lease),
    );
    let response = |fence| {
        PurgeAgentSlotResponse::new(
            fence,
            PurgeAgentSlotReceipt {
                rt_op_id: effect_key.clone(),
                slot: slot.clone(),
            },
        )
    };
    let wrong = response(lease.op_fence + 1);
    assert_eq!(
        control
            .authority
            .run(store.finish_active_agent_delete(deleting, lease, &request, &wrong, &terminal_at))
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&deleting.id).await.unwrap().as_ref(),
        Some(deleting)
    );
    let exact = response(lease.op_fence);
    control
        .authority
        .run(store.finish_active_agent_delete(deleting, lease, &request, &exact, &terminal_at))
        .await
        .unwrap()
}
