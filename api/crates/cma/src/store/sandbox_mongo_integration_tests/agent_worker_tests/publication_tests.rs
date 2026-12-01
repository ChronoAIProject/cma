use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

pub(super) async fn claim_fixture_operation(
    store: &MongoSandboxStore,
    agent: &mut Agent,
    kind: MajorOpKind,
    holder: &str,
    expires_at: &str,
) -> ActiveOpLease {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let previous = row.get_document("op_lease").ok().map(|lease| {
        mongodb::bson::deserialize_from_document::<ActiveOpLease>(lease.clone()).unwrap()
    });
    let mut lease = ActiveOpLease::successor(
        previous.as_ref(),
        format!("fixture-{}-{}", holder, agent.id),
        kind,
        holder.into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    lease.lease_until_ms = mongodb::bson::DateTime::parse_rfc3339_str(expires_at)
        .unwrap()
        .timestamp_millis();
    lease.deadline_at_ms = lease.lease_until_ms;
    agent.hydrate_operation_lease(Some(lease.clone()));
    let mut fields = agent_replacement_fields(agent).unwrap();
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&lease).unwrap(),
    );
    assert_eq!(
        store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&*agent)
    );
    lease
}

use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};

pub(super) async fn startup_ready_case(
    label: &str,
    conversation: &str,
) -> (
    Client,
    String,
    MongoSandboxStore,
    AgentStartupClaim,
    AgentStartupReady,
    String,
) {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
    let (client, name, store, admission, command_id) = c3b_startup_fixture(label).await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    ensure_startup_runtime(&store, &mut parent).await;
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let discovery = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, discovery).await.unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("expected the admitted Startup");
    };
    assert_eq!(candidate.id, agent.id);
    let claim = store
        .claim_in(&scope, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(
        claim.first_command.as_ref().unwrap().envelope.command_id,
        command_id
    );
    let proof = prepare_startup_ready(&store, &claim, conversation).await;
    (
        client,
        name,
        store,
        claim,
        proof,
        layer2_core::rfc3339_at(now),
    )
}

pub(super) async fn ensure_startup_runtime(store: &MongoSandboxStore, parent: &mut Sandbox) {
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let previous = parent.revision;
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("c".repeat(32));
    if parent.lifecycle.home.is_none() {
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 1,
                template_name: "fixture-template".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-volume-generation".into(),
        })
        .unwrap();
        parent.lifecycle.home = Some(Box::new(home));
    }
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
}

pub(super) async fn prepare_startup_ready(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    conversation: &str,
) -> AgentStartupReady {
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
        RuntimeIdentity, WorktreeTarget,
    };

    let agent = &claim.agent;
    let effect_key = claim
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let base = claim.workspace.resolved_commit.clone().unwrap();
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.to_string(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: base.clone(),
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
    let sandbox = &claim.sandbox;
    let runtime = sandbox.runtime.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    };
    let written = store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str(), "op_lease.op_id": &claim.lease.op_id},
            doc! {"$set": {
                "startup_open_payload": mongodb::bson::serialize_to_document(&payload).unwrap(),
                "startup_open_provenance": mongodb::bson::serialize_to_document(&provenance).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: effect_key.to_string(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: conversation.into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: base,
    };
    (
        client,
        name,
        store,
        claim,
        proof,
        layer2_core::rfc3339_at(now),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_publication_atomically_saves_agent_worktree_logs_and_event() {
    let (client, name, store, claim, proof, at) =
        startup_ready_case("publish", "conversation-1").await;
    let log_head = claim.agent.conversation.last_seq;
    let previous_events = store
        .sandbox_events(&claim.sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let agent = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    assert_eq!(agent.revision, claim.agent.revision + 1);
    assert_eq!(agent.status, AgentStatus::Ready);
    assert_eq!(agent.operation_fence(), claim.lease.op_fence);
    assert_eq!(
        agent.conversation.conversation_id.as_deref(),
        Some("conversation-1")
    );
    assert_eq!(
        agent.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    let tree = store
        .get_worktree(&claim.worktree.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Ready);
    assert_eq!(tree.revision, claim.worktree.revision + 1);
    assert_eq!(tree.branch, proof.worktree_branch);
    assert_eq!(tree.base_commit, proof.worktree_base_commit);
    let logs = store.agent_log(&agent.id, log_head, 10).await.unwrap();
    assert_eq!(logs.len(), 2);
    assert_eq!(
        logs.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
        [log_head + 1, log_head + 2]
    );
    assert_eq!(
        logs.iter()
            .map(|entry| entry.kind.clone())
            .collect::<Vec<_>>(),
        [
            AgentLogKind::ConversationOpened {
                conversation_id: proof.conversation_id,
                runtime_generation: proof.runtime_generation,
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ]
    );
    let events = store
        .sandbox_events(&claim.sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(&events[..previous_events.len()], previous_events.as_slice());
    assert_eq!(events.len(), previous_events.len() + 1);
    assert_eq!(
        events.last().unwrap().kind,
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }
    );
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_i64("last_seq").unwrap(),
        i64::try_from(log_head + 2).unwrap()
    );
    assert!(row.contains_key("startup_ready_receipt"));
    assert!(agent.work.lease.is_none());
    let command_id = &claim.first_command.as_ref().unwrap().envelope.command_id;
    let command = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        i64::try_from(claim.lease.op_fence).unwrap()
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_rejects_an_incorrect_agent_log_high_water_mark() {
    let (client, name) = database("agent_work_incorrect_log_high_water").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, _, claimed) = claimed_agent_work_fixture(&store, "incorrect_log_high_water").await;
    let next = advance_claimed_agent(&claimed);

    assert_eq!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "worker".into(),
                fence: claimed.operation_fence(),
                agent: next,
                worktree: None,
                appended_at: NOW.into(),
                sandbox_event: None,
                agent_logs: vec![AgentLogKind::Deleted],
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));
    assert_eq!(store.agent_log.count_documents(doc! {}).await.unwrap(), 0);

    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_work_consumes_only_the_exact_durable_stop_intent() {
    let (client, name) = database("agent_work_stop_intent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, mut worktree, initial_claimed) =
        claimed_agent_work_fixture(&store, "stop_intent").await;
    let mut scheduled = initial_claimed.clone();
    scheduled
        .request_stop(AgentStopReason::Owner, NOW.into())
        .unwrap();
    store
        .save_agent(initial_claimed.revision, scheduled.clone())
        .await
        .unwrap();
    let mut claimed = scheduled;
    let lease = claim_fixture_operation(
        &store,
        &mut claimed,
        MajorOpKind::StopAgent,
        "worker",
        MINUTE,
    )
    .await;
    let fence = lease.op_fence;

    let mut cleared = claimed.clone();
    cleared.updated_at = NOW.into();
    cleared.requested_stop_reason = None;
    cleared.revision += 1;
    assert_eq!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "worker".into(),
                fence,
                agent: cleared,
                worktree: None,
                appended_at: NOW.into(),
                sandbox_event: None,
                agent_logs: vec![],
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );

    let mut stopped = claimed.clone();
    stopped.work.settle(NOW.into());
    stopped
        .transition(
            AgentStatus::Stopped,
            NOW.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    stopped.conversation.last_seq += 1;
    let expected_worktree_revision = worktree.revision;
    worktree.transition(WorktreeStatus::Failed).unwrap();
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "worker".into(),
            fence,
            agent: stopped.clone(),
            worktree: Some(VersionedWorktree {
                expected_revision: expected_worktree_revision,
                worktree,
            }),
            appended_at: NOW.into(),
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: stopped.id.clone(),
                from: claimed.status,
                to: AgentStatus::Stopped,
            }),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: AgentStopReason::Owner.as_str().into(),
            }],
        })
        .await
        .unwrap();
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));

    client.database(&name).drop().await.unwrap();
}

mod owner_stop;
