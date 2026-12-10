use super::*;
use futures_util::future::LocalBoxFuture;

/// Await the shared-Home and distinct-Home finality scenarios in turn. Each
/// is built in a synchronous constructor and pinned on the heap, so the
/// first scenario's poll frame has returned before the second one runs.
pub(super) async fn exercise_removal_finality() {
    shared_home_finality().await;
    distinct_home_finality().await;
}

fn shared_home_finality() -> LocalBoxFuture<'static, ()> {
    Box::pin(exercise_shared_home_removal_finality())
}

fn distinct_home_finality() -> LocalBoxFuture<'static, ()> {
    Box::pin(super::super::super::retirement_retry_tests::exercise_distinct_home_finality())
}

async fn exercise_shared_home_removal_finality() {
    use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
    use layer2_core::sandbox::store::SandboxStoreError;
    let (database, store) = mongo().await;
    let fixture = Fixture::new().await;
    let parent = fixture.harness.create().await;
    store.create_sandbox(parent.clone()).await.unwrap();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "test-finality",
        member: MEMBER,
        now_ms: NOW,
    };
    let mut fresh_wakes = 0;
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |id, outcome| {
            assert_eq!(id, &parent.id);
            assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
            fresh_wakes += 1;
        })
        .await
        .unwrap()
    else {
        panic!("expected fresh retirement");
    };
    assert_eq!(fresh_wakes, 1);
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(!store.check_retirement_removal(&target, None).await.unwrap());
    let parents = database.collection::<Document>("sandboxes");
    let filter = doc! { "_id": parent.id.as_str() };
    let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    let slot_release = row
        .get_document("owner_slot_release_origin")
        .unwrap()
        .clone();
    let proofs = row
        .get_array("retirement_no_effect_proofs")
        .unwrap()
        .clone();
    let unrelated = proofs
        .iter()
        .filter(|proof| {
            proof.as_document().unwrap().get_str("kind").unwrap() != "home_storage_release"
        })
        .cloned()
        .collect::<Vec<_>>();
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": {
                "retirement_no_effect_proofs": unrelated
            }},
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .publish_retirement(&target, NOW, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(row.get_str("status").unwrap(), "retiring");
    assert!(!store.check_retirement_removal(&target, None).await.unwrap());
    assert!(row
        .get("purge_after")
        .is_none_or(|value| *value == mongodb::bson::Bson::Null));
    let mut mismatched = proofs.clone();
    let home_proof = mismatched
        .iter_mut()
        .find_map(|value| match value {
            mongodb::bson::Bson::Document(proof)
                if proof.get_str("kind").unwrap() == "home_storage_release" =>
            {
                Some(proof)
            }
            _ => None,
        })
        .unwrap();
    home_proof.insert("origin_fence", i64::try_from(receipt.op_fence).unwrap() + 1);
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": { "retirement_no_effect_proofs": mismatched } },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .publish_retirement(&target, NOW, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let predecessor: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let successor = predecessor
        .take_over("replacement-manager".into(), NOW + 5_000)
        .unwrap();
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": {
                "retirement_no_effect_proofs": proofs,
                "op_lease": mongodb::bson::serialize_to_document(&successor).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .publish_retirement(&target, NOW, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::StaleFence,
    );
    let target = RetireTarget {
        write_fence: successor.op_fence,
        ..target
    };
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone()),
    );
    let accepted = store
        .publish_retirement(&target, NOW, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(matches!(accepted, RetirementPublication::Retired { .. }));
    let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(row.get_str("status").unwrap(), "retired");
    assert_eq!(
        row.get_document("owner_slot_release_origin").unwrap(),
        &slot_release
    );
    assert!(store.check_retirement_removal(&target, None).await.unwrap());
    let deadline = row.get_str("purge_after").unwrap();
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": { "retired_at": "1970-01-01T00:00:00Z" } },
        )
        .await
        .unwrap();
    for retention_now in [None, Some(deadline)] {
        assert!(matches!(
            store.check_retirement_removal(&target, retention_now).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    parents
        .update_one(
            filter.clone(),
            doc! { "$set": { "retired_at": row.get_str("retired_at").unwrap() } },
        )
        .await
        .unwrap();
    assert!(store.check_retirement_removal(&target, None).await.unwrap());
    assert!(!store
        .check_retirement_removal(&target, Some("1970-01-01T00:00:00Z"))
        .await
        .unwrap());
    assert!(store
        .check_retirement_removal(&target, Some(deadline))
        .await
        .unwrap());
    for (instant, allowed) in [
        ("2027-01-15T09:00:59.999+01:00", false),
        ("2027-01-15T09:01:00+01:00", true),
        ("2027-01-15T07:01:00.001-01:00", true),
    ] {
        assert_eq!(
            store
                .check_retirement_removal(&target, Some(instant))
                .await
                .unwrap(),
            allowed,
        );
    }
    assert!(store
        .check_retirement_removal(&target, Some("invalid"))
        .await
        .is_err());
    assert_eq!(
        store
            .seal_retirement_with_wake(
                &RetireRequest {
                    now_ms: NOW + 50_000,
                    ..request
                },
                |_, _| panic!("terminal retirement replay must leave the outbox unwoken"),
            )
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt: receipt.clone(),
            purge_after: row.get_str("purge_after").unwrap().into(),
        }
    );
    assert_eq!(
        store
            .publish_retirement(&target, NOW + 50_000, Duration::from_secs(60))
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(parents.find_one(filter).await.unwrap().unwrap(), row);
    database.drop().await.unwrap();
}
