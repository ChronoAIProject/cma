use super::*;
use crate::store::agent_tool_open::{read_verified, OpenIdentity, OpenPublication};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, Reopened, RestartAgentPayload,
    RestartAgentReceipt, RuntimeIdentity,
};
use layer3_adapter::wire::FencedReceipt;
use layer3_adapter::ConversationId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn tool_open_requires_dispatched_successor_or_completed_receipt() {
    let (client, database, store, mut state) = persisted().await;
    let lineage = &mut state.resource.lineage;
    let tree = lineage.worktree.as_mut().unwrap();
    tree.status = WorktreeStatus::Ready;
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();
    let agent = lineage.agent.as_mut().unwrap();
    agent.status = AgentStatus::Restarting;
    agent.conversation.conversation_id = Some("original-native".into());
    agent.conversation.runtime_generation = Some(2);
    agent.work = AgentWorkState::settled(NOW.into());
    agent.revision += 1;

    let lease = ActiveOpLease::successor(
        None,
        "fixture-restart".into(),
        MajorOpKind::RestartAgent,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease.clone()));
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent");
    let options = crate::sandbox::runtime_options(agent, &lineage.sandbox, tree);
    let conversation = agent.conversation.conversation_id.clone().unwrap();
    let payload = RestartAgentPayload {
        rt_op_id: effect.to_string(),
        agent: ReopenAgent {
            agent_id: options.slot.clone(),
            conversation_id: ConversationId::new(conversation.clone()),
            cwd: options.working_directory.clone(),
            home: options.home_directory.clone(),
            launch: AgentProcessPlan {
                program: "fixture-agent".into(),
                args: vec![],
                env: Default::default(),
            },
        },
    };
    let attachment = AgentOpenRequest::new(effect.to_string(), options, Some(conversation.clone()));
    let runtime = lineage.sandbox.runtime.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: lineage.sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: lineage
                .sandbox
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
        workspace_id: Some(agent.workspace_id.to_string()),
    };
    let digest = content_digest(&payload).unwrap();
    let identity = OpenIdentity {
        effect_id: effect.as_str(),
        request_sha256: &digest,
        provenance: &provenance,
        conversation_id: Some(&conversation),
        write_fence: lease.op_fence,
    };
    let fence = i64::try_from(lease.op_fence).unwrap();
    let dispatch = doc! {
        "operation_id": &lease.op_id,
        "write_fence": fence,
        "payload_sha256": &digest,
        "payload": record_bson(&payload).unwrap(),
        "provenance": record_bson(&provenance).unwrap(),
        "attachment": record_bson(&attachment).unwrap(),
    };
    let filter = doc! {"_id": agent.id.as_str()};
    let retained_lease = record_bson(&lease).unwrap();
    let mut row = crate::store::agents::agent_document(agent).unwrap();
    row.insert("op_lease", retained_lease.clone());
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);

    row.insert("agent_restart_dispatch", dispatch.clone());
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(
        observe(&store, lineage, &identity).await,
        Some(OpenPublication::Pending)
    );
    check_changed_identity(&store, lineage, &identity).await;

    let mut ready = lineage.agent.clone().unwrap();
    ready.status = AgentStatus::Ready;
    ready.ready_at = Some(NOW.into());
    ready.revision += 1;
    ready.hydrate_operation_lease(None);
    ready.hydrate_operation_fence(lease.op_fence);
    lineage.agent = Some(ready.clone());
    let mut row = crate::store::agents::agent_document(&ready).unwrap();
    row.insert("op_lease", retained_lease);
    row.insert("agent_restart_open_qualification", dispatch);
    row.insert(
        "agent_settled_operation",
        doc! {
            "operation_id": &lease.op_id,
            "op_fence": fence,
            "observation_generation": i64::try_from(ready.revision).unwrap(),
        },
    );
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);

    let response = FencedReceipt::new(
        lease.op_fence,
        RestartAgentReceipt {
            rt_op_id: effect.to_string(),
            reopened: Reopened {
                agent_id: payload.agent.agent_id,
                conversation_id: payload.agent.conversation_id,
            },
        },
    );
    row.insert(
        "agent_restart_finality",
        doc! {
            "operation": "restart",
            "provenance": record_bson(&provenance).unwrap(),
            "response": record_bson(&response).unwrap(),
        },
    );
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(
        observe(&store, lineage, &identity).await,
        Some(OpenPublication::Published)
    );
    check_changed_identity(&store, lineage, &identity).await;

    let exact_row = row.clone();
    let dispatch = row
        .get_document_mut("agent_restart_open_qualification")
        .unwrap();
    dispatch.insert("write_fence", fence + 1);
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);

    let mut row = exact_row.clone();
    let finality = row.get_document_mut("agent_restart_finality").unwrap();
    finality.insert("operation", "startup");
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);
    save_agent_row(&store, &filter, &exact_row).await;

    lineage
        .sandbox
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    assert_eq!(observe(&store, lineage, &identity).await, None);
    client.database(&database).drop().await.unwrap();
}

async fn save_agent_row(store: &MongoSandboxStore, filter: &Document, row: &Document) {
    let result = store.agents.replace_one(filter.clone(), row).await.unwrap();
    assert_eq!(result.matched_count, 1);
}

async fn observe(
    store: &MongoSandboxStore,
    lineage: &ResourceLineage,
    identity: &OpenIdentity<'_>,
) -> Option<OpenPublication> {
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let publication = read_verified(store, &mut session, lineage, identity)
        .await
        .unwrap();
    session.abort_guarded().await.unwrap();
    publication
}

async fn check_changed_identity(
    store: &MongoSandboxStore,
    lineage: &ResourceLineage,
    identity: &OpenIdentity<'_>,
) {
    let mut changed_boot = identity.provenance.clone();
    changed_boot.runtime.boot_id = "c".repeat(32);
    let mut changed_home = identity.provenance.clone();
    changed_home.runtime.home_identity = "d".repeat(64);
    let changed_digest = "e".repeat(64);
    for (provenance, conversation_id, write_fence, request_sha256) in [
        (
            &changed_boot,
            identity.conversation_id,
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            &changed_home,
            identity.conversation_id,
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            Some("another-native"),
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            identity.conversation_id,
            identity.write_fence + 1,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            identity.conversation_id,
            identity.write_fence,
            changed_digest.as_str(),
        ),
    ] {
        let changed = OpenIdentity {
            effect_id: identity.effect_id,
            request_sha256,
            provenance,
            conversation_id,
            write_fence,
        };
        assert_eq!(observe(store, lineage, &changed).await, None);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_restart_attachment_binds_access_grant_and_notification_generations() {
    use crate::store::agent_access_requests::{AgentAccessDecision, AgentAccessPhase};
    use crate::store::sandboxes::sandbox_replacement_fields;
    use layer2_core::sandbox::agent_io::{AgentCommandStore, CommandReservationResult};
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};

    for drift in [None, Some("agent"), Some("sandbox")] {
        let (client, name, store, fixture) =
            crate::store::agent_access_requests::tests::approved_fixture().await;
        store
            .fail_access_request(fixture.lease.as_ref().unwrap(), "fixture_complete")
            .await
            .unwrap();
        let (mut agent, mut sandbox) = store.verify_access_request_lineage(&fixture).await.unwrap();
        let runtime = sandbox.runtime.as_ref().unwrap();
        let provision_generation = runtime.provision_generation.unwrap();
        let conversation_generation = provision_generation + 1;
        let attachment = doc! {
            "version": 1_i64,
            "runtime_id": &runtime.runtime_id,
            "provision_generation": i64::try_from(provision_generation).unwrap(),
            "boot_id": runtime.boot_id.as_deref().unwrap(),
            "rt_op_id": "a".repeat(64),
            "authority_fence": 7_i64,
            "conversation_id": &fixture.requester.conversation,
            "conversation_generation": i64::try_from(conversation_generation).unwrap(),
            "stream_id": mongodb::bson::Bson::Null,
        };
        agent.conversation.runtime_generation = Some(conversation_generation);
        agent.revision += 1;
        let mut fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
        fields.insert("runtime_attachment", attachment);
        store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );

        let mut proposal = fixture.proposal.clone();
        proposal.request_key = "grant-after-restart".into();
        let requested = store
            .request_agent_access(fixture.requester.clone(), proposal)
            .await
            .unwrap();
        let AgentAccessDecision::Approved {
            services,
            authorization,
            ..
        } = fixture.decision.unwrap()
        else {
            panic!("fixture grant is approved");
        };
        store
            .approve_agent_access_with_connection(
                &requested.requester.owner,
                &agent.id,
                &requested.id,
                services,
                None,
                &[],
                authorization,
                "approve-after-restart",
            )
            .await
            .unwrap();
        let claimed = store
            .claim_access_request("grant-after-restart")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, requested.id);
        let lease = claimed.lease.as_ref().unwrap();
        let updating = store
            .grant_live_access_request_services(lease)
            .await
            .unwrap();
        sandbox = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        sandbox.credential.key_generation += 1;
        let credential = sandbox.credential.current.as_mut().unwrap();
        credential.generation = sandbox.credential.key_generation;
        credential.provider_key_id = "restart-delivered-key".into();
        store
            .sandboxes
            .update_one(
                doc! {"_id": sandbox.id.as_str()},
                doc! {"$set": sandbox_replacement_fields(&sandbox).unwrap()},
            )
            .await
            .unwrap();
        let mut progress = updating.progress.clone();
        progress.delivered_runtime = sandbox.runtime.clone();
        progress.delivered_credential = sandbox.credential.current.clone();
        let notifying = store
            .advance_access_request(
                lease,
                AgentAccessPhase::Updating,
                AgentAccessPhase::Notifying,
                progress,
            )
            .await
            .unwrap();
        assert_eq!(
            notifying.progress.delivered_conversation_generation,
            Some(conversation_generation)
        );
        let selected = store.prepare_access_notification(lease).await.unwrap();
        assert!(selected.progress.notification_intent.is_some());
        if let Some(drift) = drift {
            if drift == "agent" {
                agent.conversation.runtime_generation = Some(conversation_generation + 1);
                agent.revision += 1;
                store
                    .agents
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$set":
                        crate::store::agents::agent_replacement_fields(&agent).unwrap()},
                    )
                    .await
                    .unwrap();
            } else {
                let changed = i64::try_from(provision_generation + 1).unwrap();
                store
                    .sandboxes
                    .update_one(
                        doc! {"_id": sandbox.id.as_str()},
                        doc! {"$set": {
                            "runtime_generation": changed,
                            "record.runtime.provision_generation": changed,
                            "record.lifecycle.runtime_generation_high_water": changed,
                        }},
                    )
                    .await
                    .unwrap();
            }
            let failed = store.prepare_access_notification(lease).await.unwrap();
            assert_eq!(failed.phase, AgentAccessPhase::Failed, "{drift}");
            assert_eq!(failed.notification_key(), selected.notification_key());
            assert!(failed.lease.is_none());
            assert_eq!(
                store.agent_commands.count_documents(doc! {}).await.unwrap(),
                0
            );
        } else {
            let reservation = store.notification_reservation_for_test(&selected).await;
            let fence = selected.progress.sandbox_operation_fence.unwrap();
            store
                .run_access_notification_for_test(&selected, false)
                .await;
            let current = store
                .agent_access_request(&selected.id)
                .await
                .unwrap()
                .unwrap();
            let id = current.progress.notification_command_id.as_ref().unwrap();
            let command = store.get_command(id).await.unwrap().unwrap();
            assert_eq!(
                command.receipt.envelope.command,
                selected.notification_command().unwrap()
            );
            let recovered = store.prepare_access_notification(lease).await.unwrap();
            assert_eq!(recovered.notification_key(), selected.notification_key());
            assert_eq!(
                recovered.progress.notification_command_id.as_ref(),
                Some(&command.receipt.envelope.command_id)
            );
            assert_eq!(
                store
                    .reserve_command_at_sandbox_fence(reservation, fence)
                    .await,
                Ok(CommandReservationResult::Existing(Box::new(command)))
            );
            assert_eq!(
                store.agent_commands.count_documents(doc! {}).await.unwrap(),
                1
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}
