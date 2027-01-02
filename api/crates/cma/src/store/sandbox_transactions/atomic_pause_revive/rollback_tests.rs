use super::*;
use crate::sandbox::worker::fenced_timeout::{
    QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, RollbackCause,
};
use crate::store::MongoSandboxCredentialStore;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn early_revive_rollback_replay_requires_scalar_cause_and_proof() {
    let (client, database_name, store) = database().await;
    let custody =
        MongoSandboxCredentialStore::open_maintenance_fixture(&client, &database_name).await;
    let at = layer2_core::now_rfc3339();
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &image, None).await;
    let mut ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let proof = QuiescenceProof::confirm(
        &ctx,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
    )
    .unwrap();

    let digest = "a".repeat(64);
    let filter = doc! {"_id": sandbox.id.as_str()};
    let expected_cause = bson::serialize_to_bson(&RollbackCause::Deadline).unwrap();
    let expected_proof = Bson::String(digest.clone());
    let malformed = [
        (
            expected_cause.clone(),
            expected_proof.clone(),
            Confirmed::Replayed(()),
        ),
        (
            Bson::Array(vec![expected_cause.clone()]),
            expected_proof.clone(),
            Confirmed::Superseded,
        ),
        (
            expected_cause.clone(),
            Bson::Array(vec![expected_proof.clone()]),
            Confirmed::Superseded,
        ),
        (
            bson::serialize_to_bson(&RollbackCause::EffectRefused).unwrap(),
            expected_proof,
            Confirmed::Superseded,
        ),
        (
            expected_cause.clone(),
            Bson::String("c".repeat(64)),
            Confirmed::Superseded,
        ),
        (expected_cause, Bson::Null, Confirmed::Superseded),
    ];
    for (cause, proof_digest, expected) in malformed {
        store
            .sandboxes
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "status": "paused",
                    "record.status": "paused",
                    "op_lease.phase": "fencing_rollback",
                    "op_committed_phase": "fencing_rollback",
                    "op_rollback_cause": cause,
                    "op_revive_rollback_sha256": proof_digest,
                }},
            )
            .await
            .unwrap();
        let before = store
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let outcome = store
            .publish_rolled_back_revive(
                &custody,
                &ctx,
                (proof.clone(), RollbackCause::Deadline),
                CommandFailure {
                    code: CommandFailureCode::SandboxReviveTimeout,
                    at: at.clone(),
                },
                &digest,
                |_| panic!("early replay must never prepare a write"),
            )
            .await
            .unwrap();
        assert_eq!(outcome, expected);
        assert_eq!(
            store.sandboxes.find_one(filter.clone()).await.unwrap(),
            Some(before)
        );
    }
    client.database(&database_name).drop().await.unwrap();
}
