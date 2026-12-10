//! Qualify guarded startup publication and recovery of the confirmed attachment.

mod tests;

mod claim_tests {
    use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer2_core::operation_keys::sandbox_shard_id;
    use layer2_core::profiles::content_digest;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::AgentStore;
    use layer2_core::sandbox::{
        Agent, AgentStatus, AgentStopReason, AgentTitle, AgentTitleStore, SandboxStoreError,
        SetAgentTitleOutcome,
    };
    use layer2_core::SandboxId;
    use mongodb::bson::{doc, serialize_to_bson, Document};

    async fn assert_refuses_changed_child_custody(
        fixture: &PreparedTransferFixture,
        admitted: &Agent,
        initial_command: &Document,
    ) {
        let agents = fixture.database.collection::<Document>("agents");
        let filter = doc! {"_id": fixture.agent_id.as_str()};
        let original = agents.find_one(filter.clone()).await.unwrap().unwrap();
        let mut profile = admitted.profile.clone();
        profile.content.system_prompt = "Changed settings".into();
        profile.digest = content_digest(&profile.content).unwrap();
        let foreign_sandbox = SandboxId::generate();
        let cases = [
            (
                "missing StartAgent lease",
                doc! {"$unset": {"op_lease": ""}},
            ),
            (
                "advanced StartAgent fence",
                doc! {"$set": {"op_lease.op_fence": 2_i64}},
            ),
            (
                "different operation",
                doc! {"$set": {
                    "op_lease.op_kind": serialize_to_bson(&MajorOpKind::StopAgent).unwrap(),
                }},
            ),
            (
                "Stop intent",
                doc! {"$set": {
                    "record.requested_stop_reason": serialize_to_bson(&AgentStopReason::Owner).unwrap(),
                }},
            ),
            (
                "Stopped Agent",
                doc! {"$set": {
                    "status": "stopped", "record.status": "stopped", "work_pending": false,
                }},
            ),
            (
                "different Agent profile",
                doc! {"$set": {
                    "record.profile": serialize_to_bson(&profile).unwrap(),
                }},
            ),
            (
                "different reserved session",
                doc! {"$set": {
                    "record.work.warm_conversation_id": "different-conversation",
                }},
            ),
            (
                "different Sandbox lineage",
                doc! {"$set": {
                    "sandbox_id": foreign_sandbox.as_str(),
                    "shard_id": i32::from(sandbox_shard_id(foreign_sandbox.as_str())),
                    "record.sandbox_id": foreign_sandbox.as_str(),
                }},
            ),
            (
                "already-open conversation",
                doc! {"$set": {
                    "record.conversation.conversation_id": "already-open",
                }},
            ),
        ];
        for (case, change) in cases {
            let updated = agents.update_one(filter.clone(), change).await.unwrap();
            assert_eq!(updated.modified_count, 1, "{case}");
            let changed = agents.find_one(filter.clone()).await.unwrap().unwrap();
            let result = fixture.publish(fixture.result()).await;
            assert!(
                matches!(
                    result,
                    Err(SandboxStoreError::Conflict)
                        | Ok(Confirmed::StaleFence | Confirmed::Superseded)
                ),
                "{case}: {result:?}"
            );
            assert_eq!(
                agents.find_one(filter.clone()).await.unwrap(),
                Some(changed)
            );
            assert_eq!(fixture.command().await, *initial_command);
            agents
                .replace_one(filter.clone(), original.clone())
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn prepared_claim_accepts_only_the_next_claim_and_owner_startup_metadata() {
        let fixture = PreparedTransferFixture::with_automatic_title().await;
        let receiver = fixture.receiver();
        let initial = fixture.command().await;
        let agent = fixture
            .store
            .get_agent(&fixture.agent_id)
            .await
            .unwrap()
            .unwrap();
        let title = AgentTitle::new("Owner title during prepared startup").unwrap();
        assert_eq!(
            fixture
                .store
                .set_user_agent_title(&agent.id, &title, layer2_core::now_rfc3339())
                .await
                .unwrap(),
            SetAgentTitleOutcome::Set
        );
        let edited = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(edited.title.as_deref(), Some(title.as_str()));
        assert_eq!(edited.revision, agent.revision + 1);
        assert_eq!(
            edited.conversation.last_seq,
            agent.conversation.last_seq + 1
        );

        for mismatch in 0..7 {
            let mut proof = fixture.execute(receiver.clone()).await.unwrap();
            match mismatch {
                0 => proof.resources.authority_fence += 1,
                1 => proof.resources.receipt.rt_op_id = "f".repeat(64),
                2 => proof
                    .resources
                    .receipt
                    .resources
                    .branch
                    .push_str("-different"),
                3 => proof
                    .resources
                    .receipt
                    .resources
                    .home
                    .push_str("-different"),
                4 => proof.resources.receipt.resources.base_commit = "f".repeat(40),
                5 => {
                    proof.resources.receipt.conversation_id =
                        layer3_adapter::ConversationId::new("different-conversation")
                }
                _ => proof.resources.receipt.output_stream_id = uuid::Uuid::nil(),
            }
            assert!(
                !matches!(
                    fixture.publish(proof).await,
                    Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
                ),
                "mismatch {mismatch}"
            );
            assert_eq!(
                fixture.store.get_agent(&fixture.agent_id).await.unwrap(),
                Some(edited.clone())
            );
            assert_eq!(fixture.command().await, initial);
        }
        assert_refuses_changed_child_custody(&fixture, &edited, &initial).await;
        let proof = fixture.execute(receiver.clone()).await.unwrap();
        assert_eq!(
            fixture.publish(proof).await.unwrap(),
            Confirmed::Applied(())
        );
        let ready = fixture
            .store
            .get_agent(&fixture.agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.title, edited.title);
        assert_eq!(
            ready.conversation.conversation_id,
            Some(fixture.result.receipt.conversation_id.to_string())
        );
        let first_message = edited.conversation.first_message.as_ref().unwrap();
        assert_eq!(first_message.text, "Use the retained workspace");
        assert_eq!(
            ready.conversation.first_message.as_ref(),
            Some(first_message)
        );
        let command = fixture.command().await;
        assert_eq!(command.get("_id"), initial.get("_id"));
        assert_eq!(command.get_str("status").unwrap(), "queued");
        fixture.database.drop().await.unwrap();
    }
}
