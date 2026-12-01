//! Real source/gate fixture; native transport is supplied separately by each test.
use super::*;
use crate::store::agent_log_segments::{schema, writer_gate};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};
use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
    RuntimeIdentity, WorktreeTarget,
};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

pub(super) async fn capacity_fixture(store: &MongoSandboxStore) -> Agent {
    let agent = ready_with_created(store, "activation").await;
    prepare_capacity(store, agent).await
}

pub(super) async fn prepare_capacity(store: &MongoSandboxStore, mut agent: Agent) -> Agent {
    let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    if sandbox.lifecycle.home.is_none() {
        sandbox.runtime = Some(RuntimeBinding {
            runtime_id: "retained-runtime".into(),
            runtime_version: "fixture".into(),
            boot_id: Some("a".repeat(32)),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        });
        sandbox.lifecycle.runtime_generation_high_water = 1;
        let mut home = SandboxHome::reserve(
            &sandbox.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "storage".into(),
                capacity_gib: 64,
                template_name: "empty".into(),
                template_generation: "seed".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "retained-home".into(),
            storage_generation: "original".into(),
        })
        .unwrap();
        sandbox.lifecycle.home = Some(Box::new(home));
        sandbox.revision += 1;
        store
            .sandboxes
            .update_one(
                doc! {"_id": sandbox.id.as_str()},
                doc! {"$set":
                crate::store::sandboxes::sandbox_replacement_fields(&sandbox).unwrap()},
            )
            .await
            .unwrap();
    }
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree.path = format!("{}/.worktrees/{}", workspace.path, worktree.name);
    worktree.base_commit = workspace.resolved_commit.clone().unwrap();
    worktree.revision += 1;
    replace_worktree_fixture(store, &worktree).await;
    agent.status = AgentStatus::Failed;
    agent.work.settle(agent.work.ready_at.clone());
    agent.failure = Some(TypedFailure {
        class: "agent_log_capacity_exceeded".into(),
        detail: "fixture".into(),
    });
    agent.revision += 1;
    replace_agent_fixture(store, &agent).await;
    store
        .append_agent_log(
            &agent.id,
            NOW.into(),
            AgentLogKind::LifecycleCapacityExhausted {
                failure: agent.failure.clone().unwrap(),
            },
        )
        .await
        .unwrap();
    agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    sandbox.validate().expect("valid recovery parent fixture");
    agent
        .validate_prerequisites(&worktree)
        .expect("valid recovery Agent prerequisites");
    worktree
        .validate_prerequisites(&workspace)
        .expect("valid recovery Worktree prerequisites");
    workspace
        .validate_prerequisites(&sandbox)
        .expect("valid recovery Workspace prerequisites");
    let context = layer2_core::sandbox::agent_capacity_recovery::CapacityRecoveryContext {
        agent: &agent,
        sandbox: &sandbox,
        workspace: &workspace,
        worktree: &worktree,
    };
    assert_eq!(
        context.classify(&layer2_core::now_rfc3339()),
        layer2_core::sandbox::agent_capacity_recovery::CapacityRecoveryDisposition::EvidenceRequired,
        "fixture must reach evidence admission"
    );
    let db = store.client.database(&store.agents.namespace().db);
    schema::migrate(&db).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    for name in [
        writer_gate::GateName::Segments,
        writer_gate::GateName::CapacityRecovery,
    ] {
        let (revision, mut policy) = match writer_gate::read(&db, name, &mut session).await.unwrap()
        {
            Some(current) => (current.revision, current.policy),
            None => (0, writer_gate::Policy::default()),
        };
        policy.enabled = true;
        policy.agents.push(agent.id.to_string());
        writer_gate::replace(&db, name, revision, policy, &mut session)
            .await
            .unwrap();
    }
    session.commit_transaction().await.unwrap();
    agent
}

// Segmented adoption needs the Created row written by the original admission.
pub(in crate::store::sandbox_mongo_integration_tests) async fn ready_with_created(
    store: &MongoSandboxStore,
    suffix: &str,
) -> Agent {
    let claim = claim_startup_fixture(store, suffix).await;
    ready_claimed(store, claim, suffix).await
}

pub(super) async fn ready_claimed(
    store: &MongoSandboxStore,
    claim: AgentStartupClaim,
    suffix: &str,
) -> Agent {
    let lease = store.startup_custody(&claim, None).await.unwrap().unwrap();
    assert_eq!(lease, claim.lease);
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);

    let history = store.agent_log(&claim.agent.id, 0, 3).await.unwrap();
    assert_eq!(history.len(), 1);
    let created = &history[0];
    assert_eq!(created.seq, claim.agent.conversation.last_seq);
    assert_eq!(
        created.kind,
        AgentLogKind::Created {
            workspace_id: claim.workspace.id.clone(),
            worktree_id: claim.worktree.id.clone(),
        }
    );

    let proof = record_open_fixture(store, &claim, suffix).await;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, NOW)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let worktree = store
        .get_worktree(&claim.worktree.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.operation_fence(), lease.op_fence);
    assert!(ready.operation_lease().is_none());
    assert_eq!(
        ready.conversation.conversation_id.as_ref(),
        Some(&proof.conversation_id)
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    assert_eq!(ready.conversation.last_seq, created.seq + 2);
    assert_eq!(worktree.status, WorktreeStatus::Ready);
    assert_eq!(worktree.branch, proof.worktree_branch);
    assert_eq!(worktree.base_commit, proof.worktree_base_commit);
    let history = store.agent_log(&ready.id, 0, 3).await.unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(&history[0], created);
    assert_eq!(
        history[1].kind,
        AgentLogKind::ConversationOpened {
            conversation_id: proof.conversation_id,
            runtime_generation: proof.runtime_generation,
        }
    );
    assert_eq!(
        history[2].kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready
        }
    );
    ready
}

async fn record_open_fixture(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    suffix: &str,
) -> AgentStartupReady {
    use crate::store::sandbox_mongo::record_bson;

    let effect_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let runtime = claim.sandbox.runtime.as_ref().unwrap();
    assert!(runtime.valid_boot_id());
    let home = claim.sandbox.lifecycle.home.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: claim.sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: home.attachment().unwrap().identity().unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    };
    let base = claim.workspace.resolved_commit.clone().unwrap();
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.clone(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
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
    let written = store
        .agents
        .update_one(
            doc! {"_id": claim.agent.id.as_str(), "op_lease": record_bson(&claim.lease).unwrap(),
                  "startup_open_payload": {"$exists": false}, "startup_open_provenance": {"$exists": false}},
            doc! {"$set": {"startup_open_payload": record_bson(&payload).unwrap(),
                          "startup_open_provenance": record_bson(&provenance).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: format!("conversation-{suffix}"),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: base,
        effect_key,
    }
}

// Parent pacing consumes the retained connection-failure evidence at readback.
pub(super) fn retained_connection_failure(class: &str, detail: &str) -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({
            "type": "work_step_failed",
            "step": "publish_connection",
            "failure": {"class": class, "detail": detail},
        }),
        preparation_failure: None,
    }
}
