use super::open_ready_fixture::{retained_step_completed, seed_retained_claim};
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::AgentEffect;
use layer3_adapter::{AgentHomeRequest, WorktreeRequest};

pub(in crate::store) async fn hierarchy(
    store: &MongoSandboxStore,
) -> (Agent, Sandbox, Workspace, Worktree) {
    hierarchy_with_claims(store, false, false, false).await
}

pub(super) async fn hierarchy_with_claims(
    store: &MongoSandboxStore,
    sandbox_claim: bool,
    workspace_claim: bool,
    installation_proof: bool,
) -> (Agent, Sandbox, Workspace, Worktree) {
    open_ready_fixture::install_admission_routing(store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(store).await;
    let request = admission(store, &plan, "owner", "agent-pair").await;
    let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
        unreachable!()
    };
    let SandboxAdmissionResult::Created(mut parent) = admit_at(store, request, NOW).await.unwrap()
    else {
        panic!("fresh")
    };
    if installation_proof {
        let revision = parent.revision;
        parent.work.prepared_installation_digest =
            store.completed_installation_digest(&parent).await.unwrap();
        assert!(parent.work.prepared_installation_digest.is_some());
        parent.revision += 1;
        store.save_sandbox(revision, parent.clone()).await.unwrap();
    }
    if sandbox_claim {
        parent = store
            .clone()
            .with_renewable_work(true)
            .claim_sandbox_work(&parent.id, "prepared-parent", NOW.into(), lease_deadline())
            .await
            .unwrap()
            .unwrap();
    }
    if workspace_claim {
        // Lifecycle Workspace claims wait for the ordinary parent installation
        // and credential boundary, including when the runtime was prepared.
        let previous = parent.revision;
        parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
        parent.revision += 1;
        store.save_sandbox(previous, parent.clone()).await.unwrap();
    }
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
    if workspace_claim {
        workspace = store
            .clone()
            .with_renewable_work(true)
            .claim_workspace_work(
                &workspace.id,
                "prepared-workspace",
                NOW.into(),
                lease_deadline(),
            )
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
    workspace.ready_at = Some(NOW.into());
    workspace.work.reset_schedule(NOW.into());
    workspace.revision += 1;
    store
        .save_workspace(workspace.revision - 1, workspace.clone())
        .await
        .unwrap();
    parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
    parent.credential.reaches = record.payload.plan.reaches.clone();
    parent.work.execution = Some(record.payload.plan.execution);
    parent.work.settle(NOW.into());
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "prepared");
    input.profile.content = plan.warm.workspaces[0].agents[0].content.clone();
    input.profile.digest = content_digest(&input.profile.content).unwrap();
    input.origin = AgentOrigin::Lifecycle { operation_id };
    input.creation_key = format!("lifecycle:{}", content_digest(&input.origin).unwrap());
    let admitted = store.admit_agent(input).await.unwrap();
    let agent = seed_retained_claim(store, admitted.creation().agent.clone(), "pair-worker").await;
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    (agent, parent, workspace, tree)
}

pub(in crate::store) fn intent(
    agent: &Agent,
    parent: &Sandbox,
    workspace: &Workspace,
    tree: &Worktree,
) -> AgentWorkMutation {
    let worktree = WorktreeRequest::new(
        "worktree:workspace:wt-1:add:v1",
        &workspace.name,
        &tree.name,
        tree.base_commit.clone(),
    );
    let home = AgentHomeRequest::new(
        format!("agent:{}:home:create:v1", agent.id),
        crate::sandbox::runtime_options(agent, parent, tree),
        agent.profile.content.system_prompt.clone(),
        vec![],
    );
    let lease = agent.operation_lease().unwrap();
    assert_eq!(lease.owner_member, "pair-worker");
    let mut next = agent.clone();
    next.work.cleanup_debt = vec![
        AgentCleanupDebt {
            effect: AgentEffect::AddWorktree,
            operation_id: worktree.operation_id,
            request_sha256: worktree.request_sha256,
        },
        AgentCleanupDebt {
            effect: AgentEffect::MaterializeHome,
            operation_id: home.operation_id,
            request_sha256: home.request_sha256,
        },
    ];
    next.revision += 1;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "pair-worker".into(),
        fence: lease.op_fence,
        agent: next,
        worktree: None,
        appended_at: NOW.into(),
        sandbox_event: None,
        agent_logs: vec![],
    }
}

pub(in crate::store) fn completion(agent: &Agent) -> AgentWorkMutation {
    let lease = agent.operation_lease().unwrap();
    assert_eq!(lease.owner_member, "pair-worker");
    let mut next = agent.clone();
    next.work.receipts = next
        .work
        .cleanup_debt
        .drain(..)
        .map(|debt| AgentWorkReceipt {
            effect: debt.effect,
            operation_id: debt.operation_id,
            request_sha256: debt.request_sha256,
            completed_at: NOW.into(),
        })
        .collect();
    next.work.ready_at = NOW.into();
    next.work.lease = None;
    next.work.attempts = 0;
    next.revision += 1;
    next.conversation.last_seq += 2;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "pair-worker".into(),
        fence: lease.op_fence,
        agent: next,
        worktree: None,
        appended_at: NOW.into(),
        sandbox_event: None,
        agent_logs: vec![
            retained_step_completed("add_worktree"),
            retained_step_completed("materialize_home"),
        ],
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_publishes_exact_receipts_and_transactional_parent_fences() {
    let (client, name, store) = database().await;
    let (agent, parent, workspace, tree) = hierarchy(&store).await;
    assert!(store
        .prepared_agent_replay_matches(&agent, &parent, &workspace, &tree)
        .await
        .unwrap());
    let pending = intent(&agent, &parent, &workspace, &tree);
    store.commit_agent_work(pending.clone()).await.unwrap();
    let done = completion(&pending.agent);
    store.commit_agent_work(done.clone()).await.unwrap();
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().unwrap(),
        done.agent
    );
    for (collection, id) in [
        (&store.sandboxes, parent.id.as_str()),
        (&store.workspaces, workspace.id.as_str()),
        (&store.worktrees, tree.id.as_str()),
        (&store.native_prepared, parent.id.as_str()),
    ] {
        let row = collection.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert_eq!(row.get_i64("agent_prepared_replay_fence").unwrap(), 2);
    }
    assert!(matches!(
        store.commit_agent_work(done).await,
        Err(SandboxStoreError::Conflict)
    ));
    let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
    let completed = logs
        .into_iter()
        .filter_map(|entry| match entry.kind {
            AgentLogKind::Historical { payload, .. }
                if payload["type"] == "work_step_completed" =>
            {
                Some(payload["step"].as_str().unwrap().to_owned())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(completed, ["add_worktree", "materialize_home"]);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_refuses_changed_boot_owner_profile_home_and_debt() {
    let (client, name, store) = database().await;
    let (agent, parent, workspace, tree) = hierarchy(&store).await;
    for kind in 0..7 {
        let (mut a, mut p, mut w, mut t) = (
            agent.clone(),
            parent.clone(),
            workspace.clone(),
            tree.clone(),
        );
        match kind {
            0 => p.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32)),
            1 => p.lifecycle.home.as_mut().unwrap().request.volume_id = "foreign".into(),
            2 => a.owner = SubjectId::new("foreign"),
            3 => w.profile.id = WorkspaceProfileId("wsp_foreign".into()),
            4 => t.base_commit = "d".repeat(40),
            5 => a.work.warm_conversation_id = Some("foreign".into()),
            6 => {
                a.work.cleanup_debt = vec![AgentCleanupDebt {
                    effect: AgentEffect::AddWorktree,
                    operation_id: "foreign".into(),
                    request_sha256: "e".repeat(64),
                }]
            }
            _ => unreachable!(),
        }
        assert!(
            !store
                .prepared_agent_replay_matches(&a, &p, &w, &t)
                .await
                .unwrap(),
            "case {kind}"
        );
    }
    let mut bad = intent(&agent, &parent, &workspace, &tree);
    bad.agent.work.cleanup_debt[0].request_sha256 = "e".repeat(64);
    assert!(matches!(
        store.commit_agent_work(bad).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_agent_pair_publication_refuses_parent_pause_after_intent() {
    let (client, name, store) = database().await;
    let (agent, mut parent, workspace, tree) = hierarchy(&store).await;
    let pending = intent(&agent, &parent, &workspace, &tree);
    store.commit_agent_work(pending.clone()).await.unwrap();
    let revision = parent.revision;
    let pause = ActiveOpLease::successor(
        parent.operation_lease(),
        format!("fixture-pause:{}", parent.id),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    parent.begin_pause(NOW.into(), None, pause.clone()).unwrap();
    let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    fields.insert(
        "op_lease",
        crate::store::sandbox_mongo::record_bson(&pause).unwrap(),
    );
    let updated = store
        .sandboxes
        .update_one(
            mongodb::bson::doc! { "_id": parent.id.as_str(), "revision": i64::try_from(revision).unwrap() },
            mongodb::bson::doc! { "$set": fields },
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    assert!(matches!(
        store.commit_agent_work(completion(&pending.agent)).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().unwrap(),
        pending.agent
    );
    client.database(&name).drop().await.unwrap();
}
