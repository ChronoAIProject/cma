use super::*;
use layer3_adapter::{AgentProcessAction, AgentRestartRuntime, RuntimeStatusRequest};

#[test]
fn tool_open_requires_dispatched_successor_or_completed_receipt() {
    let mut state = snapshot();
    let lineage = &mut state.resource.lineage;
    let tree = lineage.worktree.as_mut().unwrap();
    tree.status = WorktreeStatus::Ready;
    let agent = lineage.agent.as_mut().unwrap();
    agent.work.step = AgentWorkStep::RestartConversation;
    agent.conversation.conversation_id = Some("original-native".into());
    agent.conversation.runtime_generation = Some(1);
    let operation = AgentProcessAction::Open.operation_id(agent.id.as_str(), 2);
    let mut open = AgentOpenRequest::new(
        operation,
        crate::sandbox::runtime_options(agent, &lineage.sandbox, tree),
        agent.conversation.conversation_id.clone(),
    );
    let runtime = lineage.sandbox.runtime.as_ref().unwrap();
    open.restart_runtime = Some(AgentRestartRuntime {
        boot_id: runtime.boot_id.clone().unwrap(),
        runtime: RuntimeStatusRequest {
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
        },
    });
    assert!(validation::request(&state, &open, 1).is_err());
    let lineage = &mut state.resource.lineage;
    lineage
        .agent
        .as_mut()
        .unwrap()
        .work
        .cleanup_debt
        .push(AgentCleanupDebt {
            step: AgentWorkStep::OpenConversation,
            operation_id: open.operation_id.clone(),
            request_sha256: open.request_sha256.clone(),
        });
    assert!(validation::request(&state, &open, 1).is_ok());
    assert!(validation::request(&state, &open, 2).is_err());
    assert!(!crate::store::agent_tool_open::published(
        &state.resource.lineage,
        &open
    ));

    let mut other = open.clone();
    other.restart_runtime.as_mut().unwrap().boot_id = "c".repeat(32);
    assert!(validation::request(&state, &other, 1).is_err());
    let mut other = open.clone();
    other
        .restart_runtime
        .as_mut()
        .unwrap()
        .runtime
        .home_identity = "d".repeat(64);
    assert!(validation::request(&state, &other, 1).is_err());
    let mut other = open.clone();
    other.resume_conversation = Some("another-native".into());
    other.request_sha256 = other.computed_sha256();
    assert!(validation::request(&state, &other, 1).is_err());

    let lineage = &mut state.resource.lineage;
    let agent = lineage.agent.as_mut().unwrap();
    agent.work.step = AgentWorkStep::None;
    agent.work.lease = None;
    agent.work.cleanup_debt.clear();
    agent.conversation.runtime_generation = Some(2);
    agent.status = AgentStatus::Ready;
    assert!(!crate::store::agent_tool_open::published(lineage, &open));
    lineage
        .agent
        .as_mut()
        .unwrap()
        .work
        .receipts
        .push(AgentWorkReceipt {
            step: AgentWorkStep::OpenConversation,
            operation_id: open.operation_id.clone(),
            request_sha256: open.request_sha256.clone(),
            completed_at: NOW.into(),
        });
    assert!(crate::store::agent_tool_open::published(lineage, &open));
    assert!(validation::retained_request(&state, &open, 1).is_ok());
    assert!(validation::retained_request(&state, &open, 2).is_err());

    let runtime = state.resource.lineage.sandbox.runtime.as_mut().unwrap();
    runtime.provision_generation = Some(2);
    assert!(!crate::store::agent_tool_open::published(
        &state.resource.lineage,
        &open
    ));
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
            "rt_op_id": "fictional-restart-attachment",
            "authority_fence": 7_i64,
            "conversation_id": &fixture.requester.conversation,
            "conversation_generation": i64::try_from(conversation_generation).unwrap(),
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
            let CommandReservationResult::Created(command) = store
                .reserve_command_at_sandbox_fence(reservation.clone(), fence)
                .await
                .unwrap()
            else {
                panic!("fresh Restart notification must admit once");
            };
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
                Ok(CommandReservationResult::Existing(command))
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}
