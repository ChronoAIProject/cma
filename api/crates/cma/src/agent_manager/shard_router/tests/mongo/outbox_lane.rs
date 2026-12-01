use std::time::{SystemTime, UNIX_EPOCH};

use cma_service_migrations::atomic_lifecycle::{outbox_debt_indexes, OUTBOX_DEBTS};
use layer2_core::{agent_ownership::WorkScope, sandbox_shard_id, SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, WriteConcern},
    Database,
};

use crate::store::outbox_debts::{
    ClaimOutcome, DebtResource, DebtWriter, InsertOutcome, Origin, OutboxDebtStore, PendingIntent,
    UnbindTarget,
};

use super::mongo_fixture::Fixture;

pub(super) async fn assert_outbox_lane(scope: &WorkScope<'_>, members: usize) {
    let fixture = Fixture::new().await;
    let rows = fixture.db.collection::<Document>(OUTBOX_DEBTS);
    rows.create_indexes(outbox_debt_indexes()).await.unwrap();
    let outbox = fixture.store.outbox_debts();

    let local = ["sbx-e2-16", "sbx-e2-47"].map(|id| SandboxId(id.into()));
    assert!(local
        .iter()
        .all(|id| scope.buckets.contains(&sandbox_shard_id(id.as_str()))));
    let foreign: Vec<_> = (0..2048)
        .map(|index| SandboxId(format!("sbx-e2-foreign-{index}")))
        .filter(|id| !scope.buckets.contains(&sandbox_shard_id(id.as_str())))
        .take(40)
        .collect();
    assert_eq!(foreign.len(), if members == 1 { 0 } else { 40 });
    for parent in foreign {
        seed_debt(&fixture.db, &outbox, parent, 1).await;
    }
    for parent in &local {
        seed_debt(&fixture.db, &outbox, parent.clone(), 50).await;
    }

    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    fixture.take_commands(OUTBOX_DEBTS);
    assert!(outbox.due_in(&[], now, 32).await.unwrap().is_empty());
    assert!(fixture.take_commands(OUTBOX_DEBTS).is_empty());

    let complete = outbox.due_in(scope.buckets, now, 32).await.unwrap();
    let mut parents: Vec<_> = complete
        .iter()
        .map(|debt| debt.sandbox_id.as_str())
        .collect();
    parents.sort_unstable();
    assert_eq!(parents, local.each_ref().map(|parent| parent.as_str()));
    assert!(complete[0].debt_key < complete[1].debt_key);
    assert_eq!(
        fixture
            .assert_scoped_queries("Outbox", members, OUTBOX_DEBTS, scope.buckets)
            .await,
        1
    );

    for candidate in &complete {
        let page = outbox.due_in(scope.buckets, now, 1).await.unwrap();
        assert_eq!(page.as_slice(), std::slice::from_ref(candidate));
        assert_eq!(
            fixture
                .assert_scoped_queries("Outbox", members, OUTBOX_DEBTS, scope.buckets)
                .await,
            1
        );

        let (left, right) = tokio::join!(
            outbox.claim_in(candidate, scope.member_instance_id, now, now + 60_000),
            outbox.claim_in(candidate, "fixture-contending-outbox", now, now + 60_000),
        );
        let (token, winner) = match (left.unwrap(), right.unwrap()) {
            (ClaimOutcome::Claimed(token), ClaimOutcome::Superseded) => {
                (token, scope.member_instance_id)
            }
            (ClaimOutcome::Superseded, ClaimOutcome::Claimed(token)) => {
                (token, "fixture-contending-outbox")
            }
            outcomes => panic!("expected one claimed and one superseded result: {outcomes:?}"),
        };
        assert_eq!(token.debt_key, candidate.debt_key);
        assert_eq!(token.member, winner);
        assert_eq!(token.revision, 1);
        let claims = fixture.take_commands(OUTBOX_DEBTS);
        assert_eq!(claims.len(), 2);
        for command in claims {
            let filter = command.get_document("query").unwrap();
            assert_eq!(filter.get_str("_id").unwrap(), candidate.debt_key);
            assert_eq!(filter.get_str("sandbox_id").unwrap(), candidate.sandbox_id);
            assert_eq!(
                filter.get_i32("shard_id").unwrap(),
                i32::from(candidate.shard_id),
            );
            assert_eq!(filter.get_str("status").unwrap(), "pending");
        }
        let retained = rows
            .find_one(doc! {"_id": &candidate.debt_key})
            .await
            .unwrap()
            .unwrap();
        let claim = retained.get_document("claim").unwrap();
        assert_eq!(claim.get_str("member").unwrap(), token.member);
        assert_eq!(claim.get_i64("expires_at_ms").unwrap(), token.expires_at_ms);
        assert_eq!(retained.get_i64("claim_revision").unwrap(), 1);
        fixture.take_commands(OUTBOX_DEBTS);
    }

    assert!(outbox
        .due_in(scope.buckets, now, 1)
        .await
        .unwrap()
        .is_empty());
    let updated = rows
        .update_many(
            doc! {"_id": {"$in": complete.iter().map(|debt| &debt.debt_key).collect::<Vec<_>>()},
            "claim_revision": 1_i64},
            doc! {"$set": {"claim.expires_at_ms": now - 1}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 2);
    let after_expiry = outbox.due_in(scope.buckets, now, 32).await.unwrap();
    assert_eq!(after_expiry.len(), complete.len());
    for (rediscovered, original) in after_expiry.iter().zip(&complete) {
        assert_eq!(rediscovered.debt_key, original.debt_key);
        assert_eq!(rediscovered.origin, original.origin);
        assert_eq!(rediscovered.payload, original.payload);
        assert_eq!(rediscovered.claim_revision, Some(1));
        let effect_key = original.effect_key("unbind", "fixture-binding").unwrap();
        assert_eq!(
            rediscovered.effect_key("unbind", "fixture-binding"),
            Some(effect_key)
        );
    }
    fixture.db.drop().await.unwrap();
}

async fn seed_debt(database: &Database, outbox: &OutboxDebtStore, parent: SandboxId, due_ms: i64) {
    let origin = Origin {
        op_id: format!("e2-retire-{}", parent.as_str()),
        resource: DebtResource::Sandbox(parent.clone()),
        sandbox_id: parent,
        owner_id: SubjectId::new("e2-outbox-fixture"),
        op_fence: 7,
        write_fence: 7,
    };
    let mut session = database.client().start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    database
        .collection::<Document>("sandboxes")
        .insert_one(doc! {
            "_id": origin.sandbox_id.as_str(), "name": origin.sandbox_id.as_str(), "status": "retiring",
            "owner": origin.owner_id.as_str(), "revision": 1_i64, "owner_slot_released": true,
            "op_lease": {"op_id": &origin.op_id, "op_fence": 7_i64,
                         "op_kind": "retire_sandbox", "phase": "executing"},
        })
        .session(&mut session)
        .await
        .unwrap();
    let intent = PendingIntent::ChannelUnbind(vec![UnbindTarget {
        channel_id: "fixture-channel".into(),
        connection_ref: "fixture-connection".into(),
        binding_id: "fixture-binding".into(),
        version: 1,
    }]);
    assert_eq!(
        outbox
            .upsert_pending(&mut session, &origin, &[intent], due_ms)
            .await
            .unwrap(),
        [InsertOutcome::Inserted],
    );
    session.commit_transaction().await.unwrap();
}
