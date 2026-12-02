use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::agent_receiver_pause::pause_receipt_sha256;
use layer3_adapter::owner_protocol::ReceiverPauseLookup;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::DateTime;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ordinary_retire_preserves_only_the_committed_pause_predecessor() {
    let (client, name) = database("pause_receiver_retire").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for (suffix, same_predecessor) in [("pause-terminal", true), ("unrelated-terminal", false)] {
        let (active, _) = active_pause_fixture(&store, suffix).await;
        let mut session = client.start_session().await.unwrap();
        let pause_id = format!("fixture-{suffix}");
        let (session, pausing, lease) = stage_pause(&store, &mut session, &active, &pause_id, NOW)
            .await
            .unwrap();
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        let ctx = pause_context(&pausing, lease.clone());
        let runtime = pausing.runtime.as_ref().unwrap();
        let handle = RuntimeHandle::new(runtime.runtime_id.clone());
        let digest = pause_receipt_sha256(
            runtime,
            &pausing.retained_home_recovery().unwrap().home_identity,
        )
        .unwrap();
        assert_eq!(
            publish_pause(&store, &ctx, &pausing, &digest)
                .await
                .unwrap(),
            Confirmed::Applied(()),
        );
        assert_eq!(
            store
                .committed_pause_generation(active.id.as_str(), &handle)
                .await
                .unwrap(),
            Some(ctx.runtime_generation),
        );

        let filter = doc! { "_id": active.id.as_str() };
        if !same_predecessor {
            store
                .sandboxes
                .update_one(
                    filter.clone(),
                    doc! { "$set": { "op_terminal_result.op_fence": 0_i64 } },
                )
                .await
                .unwrap();
        }
        let request = RetireRequest {
            sandbox_id: &active.id,
            owner: &active.owner,
            op_id: "fixture-ordinary-delete",
            member: "fixture-deleter",
            now_ms: DateTime::now().timestamp_millis(),
        };
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap()
        else {
            panic!("expected ordinary Retire to seal");
        };
        assert_eq!(receipt.op_fence, lease.op_fence + 1);
        let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(
            reopened
                .committed_pause_generation(active.id.as_str(), &handle)
                .await
                .unwrap(),
            same_predecessor.then_some(ctx.runtime_generation),
        );
        let row = reopened
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("retirement_preemption"));
        let seal = row.get_document("retirement_seal").unwrap();
        if same_predecessor {
            let proof = seal.get_document("preceding_pause").unwrap();
            assert_eq!(proof.get_str("pause_op_id").unwrap(), lease.op_id);
            assert_eq!(proof.get_str("retire_op_id").unwrap(), receipt.op_id);
            reopened.sandboxes.update_one(
                filter,
                doc! { "$set": { "retirement_seal.preceding_pause.retire_op_id": "another-retire" } },
            ).await.unwrap();
            assert_eq!(
                reopened
                    .committed_pause_generation(active.id.as_str(), &handle)
                    .await
                    .unwrap(),
                None,
            );
        } else {
            assert!(!seal.contains_key("preceding_pause"));
        }
    }
    client.database(&name).drop().await.unwrap();
}
