//! Qualify guarded startup publication and recovery of the confirmed attachment.

mod tests;

mod claim_tests {
    use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use layer2_core::sandbox::store::AgentStore;
    use layer2_core::sandbox::AgentStatus;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn prepared_claim_accepts_only_the_next_claim_and_owner_startup_metadata() {
        let fixture = PreparedTransferFixture::new().await;
        let receiver = fixture.receiver();
        let initial = fixture.command().await;
        let agent = fixture
            .store
            .get_agent(&fixture.agent_id)
            .await
            .unwrap()
            .unwrap();
        let mut edited = agent.clone();
        edited.title = Some("Owner title during prepared startup".into());
        edited.revision += 1;
        fixture
            .store
            .save_agent(agent.revision, edited.clone())
            .await
            .unwrap();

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
        assert_eq!(fixture.command().await.get("_id"), initial.get("_id"));
        fixture.database.drop().await.unwrap();
    }
}
