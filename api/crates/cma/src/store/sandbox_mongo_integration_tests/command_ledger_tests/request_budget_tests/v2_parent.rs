use super::*;
use layer2_core::budget::TurnReservation;
use mongodb::bson::deserialize_from_document;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn existing_admission_cannot_issue_a_hold_for_a_v2_parent() {
    let (client, name) = database("request_parent_v2").await;
    let (store, scope, request) = completed_without_finality(&client, &name, None).await;
    let key = doc! {"_id": format!("turn:{}:{}", scope.agent_id, scope.turn_sequence)};
    let rows = &store.model_budget;
    let initial = rows.find_one(key.clone()).await.unwrap().unwrap();
    let record = initial.get_document("record").unwrap();
    let reservation: TurnReservation =
        deserialize_from_document(record.get_document("reservation").unwrap().clone()).unwrap();
    assert!(reservation.settled);
    assert!(!reservation.final_usage_known);
    assert_eq!(reservation.final_model_calls, None);
    assert!(!record.contains_key("certification"));
    assert_eq!(
        store.reserve_request(&scope, &request).await,
        Err(BudgetError::TurnExhausted)
    );
    assert_eq!(rows.find_one(key.clone()).await.unwrap(), Some(initial));
    let hold_rows = doc! {"_id": {"$regex": "^request(-turn)?:"}};
    assert_eq!(rows.count_documents(hold_rows.clone()).await.unwrap(), 0);

    // Seed a reader fixture after ordinary terminal settlement so the existing
    // production admission path encounters a persisted v2 parent.
    let booking_time = reservation.last_usage_at;
    let certification = doc! {
        "version": 2_i64, "cohort": "fixture-cohort", "scope": "main_execution",
        "outcome": {
            "state": "settled_awaiting_receipt",
            "debit": {
                "source": "conservative",
                "units": i64::try_from(reservation.settlement_debit()).unwrap(),
                "at": i64::try_from(booking_time).unwrap(),
                "owner_day": i64::try_from(reservation.policy.day(booking_time).unwrap()).unwrap(),
            }
        }
    };
    assert_eq!(
        rows.update_one(
            key.clone(),
            doc! {"$set": {"record.certification": certification}},
        )
        .await
        .unwrap()
        .modified_count,
        1
    );
    let seeded = rows.find_one(key.clone()).await.unwrap();
    assert_eq!(
        store.reserve_request(&scope, &request).await,
        Err(BudgetError::Unavailable)
    );
    assert_eq!(rows.find_one(key).await.unwrap(), seeded);
    assert_eq!(rows.count_documents(hold_rows).await.unwrap(), 0);
    client.database(&name).drop().await.unwrap();
}
