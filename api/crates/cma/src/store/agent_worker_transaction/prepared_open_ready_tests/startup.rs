use super::*;

pub(super) async fn assert_pause_fences_startup() {
    use super::prepared_open_ready::{parent_fence, verify_startup_source, StartupSource};
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use crate::store::sandbox_mongo::start_transaction;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentWorkDiscovery, SandboxLifecycleCommand,
        SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
        SandboxLifecycleCommandStore, StartupWorkFilter, WorktreeStore,
    };

    let (client, name, store, admission, command_id) = c3b_startup_fixture("pause_startup").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let claim = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup_ready_proof(&store, &claim).await;
    let at = layer2_core::rfc3339_at(now);

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let verified = verify_startup_source(&store, &claim, &proof, &mut session)
        .await
        .unwrap();
    assert!(matches!(verified, StartupSource::Fresh(_)));
    session.abort_transaction().await.unwrap();

    let SandboxLifecycleCommandResult::Accepted(pause) = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            claim.sandbox.id.clone(),
            claim.sandbox.owner.clone(),
            at.clone(),
            None,
        ))
        .await
        .unwrap()
    else {
        panic!("owner pause admission was refused");
    };
    assert_eq!(
        pause.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(
        pause.sandbox.status,
        layer2_core::sandbox::SandboxStatus::Pausing
    );
    assert!(matches!(
        pause.sandbox.lifecycle.operation,
        Some(layer2_core::sandbox::SandboxLifecycleOperation::Pause { .. })
    ));
    assert!(claim.sandbox.lifecycle.home.is_some());
    assert_eq!(pause.sandbox.lifecycle.home, claim.sandbox.lifecycle.home);
    let paused = store.get_sandbox(&claim.sandbox.id).await.unwrap().unwrap();
    assert_eq!(paused, pause.sandbox);
    let before = startup_pause_rows(&store, &claim).await;

    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(startup_pause_rows(&store, &claim).await, before);
    let mut refreshed = claim.clone();
    refreshed.sandbox = paused.clone();
    refreshed.sandbox_fence = parent_fence(before.0[0].as_ref().unwrap()).unwrap();
    assert_eq!(
        store
            .publish_startup_ready(&refreshed, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(startup_pause_rows(&store, &claim).await, before);
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(paused));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store.get_worktree(&claim.worktree.id).await.unwrap(),
        Some(claim.worktree)
    );
    let command = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "pending_startup");
    assert!(!command.contains_key("startup_release_fence"));
    client.database(&name).drop().await.unwrap();
}

async fn startup_pause_rows(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
) -> (Vec<Option<Document>>, u64, u64) {
    let mut rows = Vec::new();
    for (collection, id) in [
        (&store.sandboxes, claim.sandbox.id.as_str()),
        (&store.workspaces, claim.workspace.id.as_str()),
        (&store.worktrees, claim.worktree.id.as_str()),
        (&store.native_prepared, claim.sandbox.id.as_str()),
        (&store.agents, claim.agent.id.as_str()),
    ] {
        rows.push(collection.find_one(doc! {"_id": id}).await.unwrap());
    }
    let log = store
        .agent_log
        .count_documents(doc! {"agent_id": claim.agent.id.as_str()})
        .await
        .unwrap();
    let events = store
        .sandbox_events
        .count_documents(doc! {"sandbox_id": claim.sandbox.id.as_str()})
        .await
        .unwrap();
    (rows, log, events)
}

pub(in crate::store) async fn startup_ready_proof(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
) -> layer2_core::sandbox::store::AgentStartupReady {
    let effect_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
    };
    assert_ne!(claim.workspace.name, claim.workspace.id.as_str());
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.to_string(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: claim.workspace.resolved_commit.clone().unwrap(),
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
    let provenance = super::persistence::startup_open_provenance(claim).unwrap();
    store
        .agents
        .update_one(
            doc! {"_id": claim.agent.id.as_str()},
            doc! {"$set": {
                "startup_open_payload": record_bson(&payload).unwrap(),
                "startup_open_provenance": record_bson(&provenance).unwrap(),
            }},
        )
        .await
        .unwrap();
    layer2_core::sandbox::store::AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        effect_key: effect_key.to_string(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: claim.workspace.resolved_commit.clone().unwrap(),
    }
}

pub(super) async fn assert_startup_ready_refusals(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::{Superseded, Unresolved};
    let before = startup_pause_rows(store, claim).await;
    let mut changed = proof.clone();
    changed.open_request_sha256 = "c".repeat(64);
    assert_eq!(
        store
            .publish_startup_ready(claim, &changed, at)
            .await
            .unwrap(),
        Superseded
    );
    let mut wrong_sandbox = claim.clone();
    wrong_sandbox.sandbox.id = layer2_core::SandboxId("sbx_wrong".into());
    let mut wrong_workspace = claim.clone();
    wrong_workspace.workspace.id = layer2_core::WorkspaceId("ws_wrong".into());
    let mut stale_tree = claim.clone();
    stale_tree.worktree.revision += 1;
    for altered in [&wrong_sandbox, &wrong_workspace, &stale_tree] {
        assert!(store
            .startup_custody(altered, None)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .publish_startup_ready(altered, proof, at)
                .await
                .unwrap(),
            Superseded
        );
    }
    let mut altered_origin = claim.clone();
    let mut lease = mongodb::bson::serialize_to_document(&claim.lease).unwrap();
    lease.insert("admitted_fence", 2_i64);
    altered_origin.lease = mongodb::bson::deserialize_from_document(lease).unwrap();
    assert!(store
        .startup_custody(&altered_origin, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(startup_pause_rows(store, claim).await, before);

    let key = claim
        .first_command_hold
        .as_ref()
        .expect("budgeted startup fixture");
    let filter = doc! {"_id": key};
    let hold = store
        .model_budget
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    for change in [
        doc! {"record.reservation": {}},
        doc! {"record.agent_id": "agent_wrong"},
    ] {
        store
            .model_budget
            .update_one(filter.clone(), doc! {"$set": change})
            .await
            .unwrap();
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Unresolved
        );
        assert_eq!(startup_pause_rows(store, claim).await, before);
        store
            .model_budget
            .replace_one(filter.clone(), &hold)
            .await
            .unwrap();
    }
    let filter = doc! {"_id": claim.agent.id.as_str()};
    let before = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    for update in [
        doc! {"$unset": {"startup_open_provenance": ""}},
        doc! {"$set": {"startup_open_provenance.runtime.boot_id": "b".repeat(32)}},
        doc! {"$set": {"startup_open_provenance.workspace_id": "wrong-workspace"}},
        doc! {"$set": {"startup_open_payload.resources.worktree.workspace": claim.workspace.id.as_str()}},
    ] {
        store
            .agents
            .update_one(filter.clone(), update)
            .await
            .unwrap();
        let malformed = startup_pause_rows(store, claim).await;
        let mut exact_digest = proof.clone();
        let row = malformed.0[4].as_ref().unwrap();
        let payload: layer3_adapter::wire::v4::OpenAgentCompletePayload =
            mongodb::bson::deserialize_from_bson(row["startup_open_payload"].clone()).unwrap();
        exact_digest.open_request_sha256 = layer2_core::profiles::content_digest(&payload).unwrap();
        assert_eq!(
            store
                .publish_startup_ready(claim, &exact_digest, at)
                .await
                .unwrap(),
            Superseded
        );
        assert_eq!(startup_pause_rows(store, claim).await, malformed);
        store
            .agents
            .replace_one(filter.clone(), &before)
            .await
            .unwrap();
    }
    let renewed = store
        .startup_custody(claim, Some(&claim.lease))
        .await
        .unwrap()
        .unwrap();
    assert!(renewed.lease_until_ms >= claim.lease.lease_until_ms);
    assert_eq!(renewed.originating_fence(), claim.lease.originating_fence());
}
pub(super) async fn assert_malformed_startup_release(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::Unresolved;
    assert_ready_attachment_replay(store, claim, proof, at).await;
    let id = &claim.first_command.as_ref().unwrap().envelope.command_id;
    let filter = doc! {"_id": id.as_str()};
    let original = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    for change in [
        doc! {"startup_release_fence": 1_i32},
        doc! {"startup_operation.extra": true},
        doc! {"status": "pending_startup", "record.status": "pending_startup"},
    ] {
        let before = startup_pause_rows(store, claim).await;
        store
            .agent_commands
            .update_one(filter.clone(), doc! {"$set": change})
            .await
            .unwrap();
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Unresolved
        );
        assert_eq!(startup_pause_rows(store, claim).await, before);
        store
            .agent_commands
            .replace_one(filter.clone(), &original)
            .await
            .unwrap();
    }
}

async fn assert_ready_attachment_replay(
    store: &MongoSandboxStore,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication::{Replayed, Unresolved};
    let filter = doc! {"_id": claim.agent.id.as_str()};
    let ready = store
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let provenance = super::persistence::startup_open_provenance(claim).unwrap();
    assert_eq!(
        ready
            .get_document("startup_ready_receipt")
            .unwrap()
            .get("open_provenance"),
        Some(&record_bson(&provenance).unwrap())
    );
    assert_eq!(
        ready
            .get_document("runtime_attachment")
            .unwrap()
            .get("stream_id"),
        Some(&Bson::Null)
    );
    assert!(!ready.contains_key("startup_open_payload"));
    assert!(!ready.contains_key("startup_open_provenance"));
    for update in [
        doc! {"$unset": {"startup_ready_receipt.open_provenance": ""}},
        doc! {"$set": {"startup_ready_receipt.open_provenance.originating_fence": 52_i64}},
        doc! {"$unset": {"runtime_attachment": ""}},
        doc! {"$set": {"runtime_attachment.conversation_generation": 52_i64}},
    ] {
        store
            .agents
            .update_one(filter.clone(), update)
            .await
            .unwrap();
        let malformed = startup_pause_rows(store, claim).await;
        assert_eq!(
            store.publish_startup_ready(claim, proof, at).await.unwrap(),
            Unresolved
        );
        assert_eq!(startup_pause_rows(store, claim).await, malformed);
        store
            .agents
            .replace_one(filter.clone(), &ready)
            .await
            .unwrap();
    }
    assert_eq!(
        store.publish_startup_ready(claim, proof, at).await.unwrap(),
        Replayed
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn segmented_startup_lost_reply_requires_runtime_attachment_and_open_origin() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use crate::store::agent_log_segments::{publication, schema, writer_gate};
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::AgentLogPublicationIdentity;
    use layer2_core::sandbox::AgentLogKind;
    let (client, name, store, admission, _) = c3b_startup_fixture("segmented_attachment").await;
    let store = store.with_segment_adoption_enabled(true);
    let database = client.database(&name);
    schema::migrate(&database).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&database).await;
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    writer_gate::replace(
        &database,
        writer_gate::GateName::Segments,
        0,
        writer_gate::Policy {
            enabled: true,
            agents: vec![admission.agent_id.to_string()],
            ..Default::default()
        },
        &mut session,
    )
    .await
    .unwrap();
    session.commit_transaction().await.unwrap();
    let at = layer2_core::now_rfc3339();
    let kind = AgentLogKind::ModeChanged {
        mode: "code".into(),
    };
    let identity = AgentLogPublicationIdentity {
        key: "adopt-before-startup".into(),
        fingerprint: publication::request_digest(&kind)
            .unwrap()
            .bytes
            .try_into()
            .unwrap(),
        appended_at: at.clone(),
    };
    store
        .append_agent_log_keyed(&admission.agent_id, &identity, kind)
        .await
        .unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id": admission.agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(crate::store::agent_log_segments::read_format(&row)
        .unwrap()
        .is_some());
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id,
        sandbox_id: agent.sandbox_id,
        shard_id,
        placement_revision: 1,
    };
    let claim = store
        .claim_in(&scope, &candidate, std::time::SystemTime::now(), None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup_ready_proof(&store, &claim).await;
    publish_startup_with_lost_acknowledgement(&name, &claim, &proof, &at).await;
    assert_ready_attachment_replay(&store, &claim, &proof, &at).await;
    database.drop().await.unwrap();
}
