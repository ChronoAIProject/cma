use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentEffect;
use layer3_adapter::{AgentHomeRequest, AgentOpenRequest, WorktreeRequest};

pub(crate) async fn hierarchy(store: &MongoSandboxStore) -> (Agent, Sandbox, Workspace, Worktree) {
    hierarchy_with_plan(store, plan()).await
}

pub(crate) async fn adoption_policy(
    client: &mongodb::Client,
    name: &str,
    agent_id: &str,
    revision: i64,
    enabled: bool,
) {
    adoption_policies(client, name, agent_id, agent_id, revision, enabled).await;
}

pub(crate) async fn adoption_policies(
    client: &mongodb::Client,
    name: &str,
    writer_agent: &str,
    recovery_agent: &str,
    revision: i64,
    enabled: bool,
) {
    use crate::store::agent_log_segments::{
        schema,
        writer_gate::{self, GateName, Policy},
    };
    let db = client.database(name);
    if revision == 0 {
        schema::migrate(&db).await.unwrap();
        crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    }
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    for (gate, agent_id) in [
        (GateName::Segments, writer_agent),
        (GateName::CapacityRecovery, recovery_agent),
    ] {
        let policy = Policy {
            enabled,
            agents: enabled.then(|| agent_id.to_owned()).into_iter().collect(),
            ..Policy::default()
        };
        writer_gate::replace(&db, gate, revision, policy, &mut session)
            .await
            .unwrap();
    }
    session.commit_transaction().await.unwrap();
}

pub(super) fn install_admission_routing(store: &MongoSandboxStore) {
    if store.sandbox_admission_routing().is_none() {
        store.install_sandbox_admission_routing_fixture().unwrap();
    }
}

async fn admit_hierarchy(
    store: &MongoSandboxStore,
    plan: NativePreparedPlan,
) -> (Agent, Sandbox, Workspace) {
    install_admission_routing(store);
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(store).await;
    let request = admission(store, &plan, "owner", "agent-open-ready").await;
    let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
        unreachable!()
    };
    let SandboxAdmissionResult::Created(mut parent) = admit_at(store, request, NOW).await.unwrap()
    else {
        panic!("fresh")
    };
    let (_, profile) = actual_profiles(&plan);
    let mut candidate = crate::store::agent_access_fixtures::workspace(&parent, "prepared");
    candidate.profile = profile;
    candidate.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    candidate.name = "workspace".into();
    candidate.path = "/home/cma/workspace".into();
    candidate.status = WorkspaceStatus::Preparing;
    candidate.resolved_commit = None;
    candidate.ready_at = None;
    candidate.work = WorkspaceWorkState::new(NOW.into());
    let WorkspaceAdmissionResult::Created(mut workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: candidate,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: NOW.into(),
        })
        .await
        .unwrap()
    else {
        panic!("fresh workspace")
    };
    let previous = parent.revision;
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    parent.lifecycle.home = record.payload.home.clone();
    parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
    parent.credential.reaches = record.payload.plan.reaches.clone();
    parent.work.execution = Some(record.payload.plan.execution);
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
    workspace.ready_at = Some(NOW.into());
    workspace.revision += 1;
    store
        .save_workspace(workspace.revision - 1, workspace.clone())
        .await
        .unwrap();
    parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.work.settle(NOW.into());
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "prepared");
    input.profile.content = plan.warm.workspaces[0].agents[0].content.clone();
    input.profile.digest = content_digest(&input.profile.content).unwrap();
    input.origin = AgentOrigin::Lifecycle { operation_id };
    input.creation_key = format!("lifecycle:{}", content_digest(&input.origin).unwrap());
    let admitted = store.admit_agent(input).await.unwrap();
    (admitted.creation().agent.clone(), parent, workspace)
}

async fn claim_hierarchy_with_plan(
    store: &MongoSandboxStore,
    plan: NativePreparedPlan,
) -> AgentStartupClaim {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};

    let (agent, parent, _) = admit_hierarchy(store, plan).await;
    let buckets = [layer2_core::sandbox_shard_id(parent.id.as_str())];
    let scope = WorkScope {
        member_instance_id: "open-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let due = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let [candidate] = due.candidates.as_slice() else {
        panic!("one prepared startup candidate");
    };
    assert_eq!(candidate.id, agent.id);
    assert_eq!(candidate.sandbox_id, parent.id);
    store
        .claim_in(&scope, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .expect("prepared startup claim")
}

pub(crate) async fn hierarchy_with_plan(
    store: &MongoSandboxStore,
    plan: NativePreparedPlan,
) -> (Agent, Sandbox, Workspace, Worktree) {
    let (agent, parent, workspace) = admit_hierarchy(store, plan).await;
    let agent = seed_retained_claim(store, agent, "open-worker").await;
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let mut current = agent.clone();
    let options = crate::sandbox::runtime_options(&current, &parent, &tree);
    let add = WorktreeRequest::new(
        "worktree:workspace:wt-1:add:v1",
        "workspace",
        "wt-1",
        tree.base_commit.clone(),
    );
    let home = AgentHomeRequest::new(
        format!("agent:{}:home:create:v1", current.id),
        options.clone(),
        current.profile.content.system_prompt.clone(),
        vec![],
    );
    let open = AgentOpenRequest::new(format!("agent:{}:open:v1", current.id), options, None);
    current.work.receipts = [
        (
            AgentEffect::AddWorktree,
            add.operation_id,
            add.request_sha256,
        ),
        (
            AgentEffect::MaterializeHome,
            home.operation_id,
            home.request_sha256,
        ),
    ]
    .into_iter()
    .map(|(effect, operation_id, request_sha256)| AgentWorkReceipt {
        effect,
        operation_id,
        request_sha256,
        completed_at: NOW.into(),
    })
    .collect();
    current.work.cleanup_debt = vec![AgentCleanupDebt {
        effect: AgentEffect::OpenConversation,
        operation_id: open.operation_id,
        request_sha256: open.request_sha256,
    }];
    current.revision += 1;
    store
        .save_agent(agent.revision, current.clone())
        .await
        .unwrap();
    (current, parent, workspace, tree)
}

pub(super) async fn seed_startup_custody(
    store: &MongoSandboxStore,
    agent: &Agent,
    holder: &str,
    fence: u64,
) -> Agent {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.owner_member, "unclaimed");
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    if fence == 1 {
        lease.owner_member = holder.into();
        let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
        lease.lease_until_ms = now + lease_ms;
    } else {
        lease = lease.take_over(holder.into(), now).unwrap();
    }
    assert_eq!(lease.op_fence, fence);
    let result = store
        .agents
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "revision": i64::try_from(agent.revision).unwrap(),
                "op_lease.op_kind": "start_agent",
                "op_lease.op_fence": 1_i64,
                "op_lease.owner_member": "unclaimed",
            },
            doc! {"$set": {
                "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

pub(super) async fn seed_retained_claim(
    store: &MongoSandboxStore,
    agent: Agent,
    holder: &str,
) -> Agent {
    let mut agent = seed_startup_custody(store, &agent, holder, 1).await;
    let revision = agent.revision;
    // Retained publication fixtures also exercise the historical work envelope.
    agent.work.next_fence = 2;
    agent.work.lease = Some(AgentWorkLease {
        holder: holder.into(),
        fence: 1,
        expires_at: EXPIRED.into(),
    });
    agent.revision += 1;
    let fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
    let result = store
        .agents
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "revision": i64::try_from(revision).unwrap(),
                "op_lease.op_fence": 1_i64,
                "op_lease.owner_member": holder,
            },
            doc! {"$set": fields},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_open_hierarchy_claims_the_admitted_startup_operation() {
    let (client, database, store) = database().await;
    let claim = claim_hierarchy_with_plan(&store, plan()).await;
    let AgentOrigin::Lifecycle { operation_id } = &claim.agent.origin else {
        panic!("prepared Agent lifecycle origin");
    };
    assert_eq!(&claim.lease.op_id, operation_id);
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.lease.owner_member, "open-worker");
    assert_eq!(claim.lease.op_fence, 1);
    assert_eq!(claim.agent.sandbox_id, claim.sandbox.id);
    assert_eq!(claim.agent.workspace_id, claim.workspace.id);
    assert_eq!(claim.agent.worktree_id, claim.worktree.id);
    assert_eq!(
        claim.agent.work.warm_conversation_id.as_deref(),
        Some("prepared-session")
    );
    assert!(claim.first_command.is_none());
    client.database(&database).drop().await.unwrap();
}

pub(super) fn retained_step_completed(step: &str) -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({"type": "work_step_completed", "step": step}),
        preparation_failure: None,
    }
}

pub(in crate::store) fn completion(agent: &Agent, tree: &Worktree) -> AgentWorkMutation {
    let stamp = NOW.to_string();
    let fence = agent.work.lease.as_ref().unwrap().fence;
    let mut next = agent.clone();
    let debt = next.work.cleanup_debt.pop().unwrap();
    next.work.receipts.push(AgentWorkReceipt {
        effect: debt.effect,
        operation_id: debt.operation_id,
        request_sha256: debt.request_sha256,
        completed_at: stamp.clone(),
    });
    next.conversation.conversation_id = next.work.warm_conversation_id.clone();
    next.conversation.runtime_generation = Some(1);
    assert!(next.work.owns("open-worker", fence));
    next.work.settle(stamp.clone());
    next.transition(AgentStatus::Ready, stamp.clone(), None)
        .unwrap();
    next.conversation.last_seq += 3;
    let mut ready = tree.clone();
    ready.transition(WorktreeStatus::Ready).unwrap();
    let logs = vec![
        retained_step_completed("open_conversation"),
        AgentLogKind::ConversationOpened {
            conversation_id: next.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "open-worker".into(),
        fence,
        agent: next,
        worktree: Some(VersionedWorktree {
            expected_revision: tree.revision,
            worktree: ready,
        }),
        appended_at: stamp,
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }),
        agent_logs: logs,
    }
}
