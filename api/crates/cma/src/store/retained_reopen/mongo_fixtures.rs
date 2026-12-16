//! Real-Mongo recovery fixtures use complete creation/publication history.
use crate::store::{
    agent_log::log_document,
    agents::agent_document,
    sandbox_mongo::{record_bson, signed, MongoSandboxStore},
    sandbox_unpublished_recovery::mongo_integration_tests::fixture,
    sandboxes::sandbox_replacement_fields,
};
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    store::{SandboxStore, WorkspaceStore, WorktreeStore},
    *,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-09-05T00:30:00Z";

/// Pinned on the heap before the caller polls it, so test frames that await
/// this fixture reserve no construction temporary of its state.
pub(in crate::store) fn reopen_fixture<'a>(
    store: &'a MongoSandboxStore,
    id: &'a str,
) -> impl std::future::Future<Output = RetainedReopenRequest> + 'a {
    Box::pin(build_reopen_fixture(store, id))
}

async fn build_reopen_fixture(store: &MongoSandboxStore, id: &str) -> RetainedReopenRequest {
    let original = fixture(store, id).await;
    let mut parent = original.snapshot.sandbox;
    parent.runtime.as_mut().unwrap().runtime_version =
        format!("registry.example/machine@sha256:{}", "a".repeat(64));
    parent.profile.content.runtime_image =
        Some(parent.runtime.as_ref().unwrap().runtime_version.clone());
    parent.credential.delivered = true;
    parent.revision += 1;
    store
        .sandboxes
        .replace_one(
            doc! {"_id": parent.id.as_str()},
            crate::store::sandboxes::sandbox_document(&parent, 0).unwrap(),
        )
        .await
        .unwrap();
    let mut child = original.snapshot.agents[0].clone();
    child.conversation.queued_messages.clear();
    child.conversation.last_seq = 3;
    let workspace = Workspace {
        id: child.workspace_id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: layer2_core::profiles::WorkspaceProfileSnapshot {
            id: layer2_core::WorkspaceProfileId("wkp_retained".into()),
            revision: 1,
            digest: "a".repeat(64),
            content: layer2_core::profiles::WorkspaceProfileContent {
                location: layer2_core::profiles::WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("c".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 2,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: child.workspace_id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "c".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };

    store.create_workspace(workspace).await.unwrap();
    store.create_worktree(tree).await.unwrap();
    store
        .agents
        .replace_one(
            doc! {"_id": child.id.as_str()},
            agent_document(&child).unwrap(),
        )
        .await
        .unwrap();
    store
        .agent_log
        .delete_many(doc! {"agent_id": child.id.as_str()})
        .await
        .unwrap();
    for (i, kind) in [
        AgentLogKind::Created {
            workspace_id: child.workspace_id.clone(),
            worktree_id: child.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: child.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Paused,
        },
    ]
    .into_iter()
    .enumerate()
    {
        store
            .agent_log
            .insert_one(
                log_document(&AgentLogEntry {
                    agent_id: child.id.clone(),
                    seq: i as u64 + 1,
                    appended_at: NOW.into(),
                    kind,
                })
                .unwrap(),
            )
            .await
            .unwrap();
    }
    let snapshot = store.retained_reopen_snapshot(&parent.id).await.unwrap();
    snapshot.validate().unwrap();
    let provider_plan = serde_json::json!({"version": 1, "idleReopen": true});
    let proof = RetainedReopenProof {
        expected_runtime: parent.runtime.clone().unwrap(),
        observed_boot: "c".repeat(32),
        home_identity: snapshot.retained.source().unwrap().home_identity,
        provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(&provider_plan)
            .unwrap(),
        provider_plan,
        histories: vec![layer3_adapter::RecoveryConversationHistory {
            agent_id: child.id.to_string(),
            conversation_id: child.conversation.conversation_id.clone().unwrap(),
            history_sha256: "d".repeat(64),
        }],
    };
    RetainedReopenRequest {
        repeat_authorized: false,
        snapshot,
        proof,
        key_sha256: "e".repeat(64),
        requested_at: NOW.into(),
    }
}

pub(super) async fn row(store: &MongoSandboxStore, id: &SandboxId) -> Document {
    store
        .sandboxes
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap()
}

pub(super) fn legacy_request(
    snapshot: RetainedReopenSnapshot,
    key: String,
) -> RetainedReopenRequest {
    let plan = serde_json::json!({"synthetic":"idle-reopen"});
    let source = snapshot.retained.source().unwrap();
    let proof = RetainedReopenProof {
        expected_runtime: source.binding.clone(),
        observed_boot: "d".repeat(32),
        home_identity: source.home_identity,
        provider_plan_sha256:
            layer2_core::sandbox::SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan)
                .unwrap(),
        provider_plan: plan,
        histories: snapshot
            .retained
            .agents
            .iter()
            .map(|agent| layer3_adapter::RecoveryConversationHistory {
                agent_id: agent.id.to_string(),
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                history_sha256: "e".repeat(64),
            })
            .collect(),
    };
    proof.validate(&snapshot).unwrap();
    RetainedReopenRequest {
        repeat_authorized: false,
        snapshot,
        proof,
        key_sha256: key,
        requested_at: NOW.into(),
    }
}

/// Pinned on the heap before the caller polls it, like `reopen_fixture`.
pub(super) fn save_failed_revival<'a>(
    store: &'a MongoSandboxStore,
    id: &'a SandboxId,
) -> impl std::future::Future<Output = ()> + 'a {
    Box::pin(write_failed_revival(store, id))
}

async fn write_failed_revival(store: &MongoSandboxStore, id: &SandboxId) {
    let current = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Reviving);
    let lease = current.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let at = current.updated_at.clone();
    let source = current.retained_runtime_binding().unwrap();
    let source_generation = source.provision_generation.unwrap();
    let mut reserved = current.clone();
    let generation = reserved
        .reserve_lifecycle_runtime_generation(
            source_generation.checked_add(1).unwrap(),
            &lease.owner_member,
            lease.op_fence,
            at.clone(),
        )
        .unwrap();
    let stored_generation = signed(generation, "reserved fixture generation").unwrap();
    let stored_lease = record_bson(lease).unwrap();
    let mut reservation = sandbox_replacement_fields(&reserved).unwrap();
    reservation.insert("runtime_generation", stored_generation);
    reservation.insert("op_lease", stored_lease.clone());
    let reserved_write = store
        .sandboxes
        .update_one(
            doc! {
                "_id": id.as_str(), "status": "reviving",
                "revision": signed(current.revision, "Sandbox revision").unwrap(),
                "op_lease": &stored_lease,
            },
            doc! { "$set": reservation },
        )
        .await
        .unwrap();
    assert_eq!(reserved_write.matched_count, 1);
    assert_eq!(
        store.get_sandbox(id).await.unwrap().as_ref(),
        Some(&reserved)
    );

    let mut failed = reserved.clone();
    // The retained-reopen receipt tests start from a stored failed predecessor.
    // Keep the synthetic replacement identity so later admission can qualify it.
    let mut replacement = *failed.lifecycle.suspended_runtime.take().unwrap();
    assert!(generation > replacement.provision_generation.unwrap());
    replacement.provision_generation = Some(generation);
    replacement.boot_id = Some("c".repeat(32));
    assert_ne!(
        replacement.boot_id,
        current.retained_runtime_binding().unwrap().boot_id
    );
    replacement.bound_at = at.clone();
    failed.runtime = Some(replacement);
    failed.lifecycle.home_recovery = None;
    failed.lifecycle.runtime_provision = None;
    failed.lifecycle.paused_notice = None;
    failed.work.settle(at.clone());
    let failure =
        SandboxReviveFailureClass::RestoreFailed.typed_failure("synthetic failed installation");
    failed
        .transition(SandboxStatus::Failed, at.clone(), Some(failure.clone()))
        .unwrap();
    let mut terminal = lease.clone();
    terminal.phase = OpExecPhase::FencingRollback;
    failed.hydrate_operation_lease(Some(terminal.clone()));
    failed.validate().unwrap();

    let mut session = store.client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    let mut fields = sandbox_replacement_fields(&failed).unwrap();
    fields.insert("op_lease", record_bson(&terminal).unwrap());
    let updated = store
        .sandboxes
        .update_one(
            doc! {
                "_id": id.as_str(), "status": "reviving",
                "revision": signed(reserved.revision, "Sandbox revision").unwrap(),
                "op_lease": stored_lease, "runtime_generation": stored_generation,
            },
            doc! { "$set": fields },
        )
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let event = crate::store::sandbox_events::append_and_meter(
        store,
        &mut session,
        id,
        at,
        SandboxEventKind::Failed { failure },
        crate::store::sandbox_events::Metering::Unchanged,
    )
    .await;
    match event {
        Ok(_) => session.commit_transaction().await.unwrap(),
        Err(crate::store::sandbox_events::TransactionEventError::Domain(error)) => {
            panic!("{error}")
        }
        Err(crate::store::sandbox_events::TransactionEventError::Driver(error)) => {
            panic!("{error}")
        }
    }
}
