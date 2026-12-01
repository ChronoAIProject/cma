use super::*;

fn policy() -> BudgetPolicy {
    BudgetPolicy {
        owner_day_limit: 1_750,
        turn_limit: 500,
        max_calls_per_turn: 3,
        day_timezone: "UTC".into(),
        input_token_units: 1,
        output_token_units: 3,
        max_unobserved_units: 100,
        usage_timeout_seconds: 10,
    }
}

#[test]
fn daily_availability_keeps_reservations_across_midnight() {
    let policy = policy();
    let now = layer2_core::seconds_from_rfc3339("2026-01-01T23:59:59Z").unwrap();
    let row = OwnerBudget {
        day: policy.day(now).unwrap(),
        spent: 1_600,
        reserved: 300,
        token_units: Some([1, 3]),
        day_timezone: Some("UTC".into()),
    };
    let before = view(Some(row.clone()), &policy, now).unwrap();
    assert_eq!(before.limit, 1_750);
    assert_eq!(before.available, Some(0));
    assert_eq!(before.reset_at, now + 1);
    let after = view(Some(row.clone()), &policy, now + 1).unwrap();
    assert_eq!(after.available, Some(1_450));
    assert_eq!(after.reset_at, now + 86_401);
    let uninitialized = view(None, &policy, now).unwrap();
    assert_eq!(uninitialized.limit, 1_750);
    assert_eq!(uninitialized.available, None);

    let incompatible = BudgetPolicy {
        output_token_units: 4,
        ..policy
    };
    assert_eq!(
        view(Some(row), &incompatible, now + 1).err(),
        Some(BudgetError::Unavailable)
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reads_effective_owner_ledger_without_creating_or_modifying_rows() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use layer2_core::budget::{BudgetSettings, OwnerBudgetPolicy, PlatformBudgetPolicy};

    let (client, name, store) = database().await;
    let owner = SubjectId::new("quota-owner");
    let other = SubjectId::new("quota-other");
    assert!(store.owner_daily_budget(&owner).await.unwrap().is_none());
    let policy = policy();
    let settings = layer2_core::PlatformSettings {
        model_budget: BudgetSettings {
            enabled: true,
            default_policy: Some(BudgetPolicy {
                owner_day_limit: 2_050,
                ..policy.clone()
            }),
            owners: vec![OwnerBudgetPolicy {
                owner: owner.clone(),
                policy: policy.clone(),
            }],
            platform: Some(PlatformBudgetPolicy {
                period_cap: 10_000,
                period_start: "2026-01-01T00:00:00Z".into(),
                period_end: "2100-01-01T00:00:00Z".into(),
                warning_percent: 80,
                stop_percent: 100,
                protected_reserve: 0,
                lag_allowance: 0,
                cloud: None,
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    store
        .budget_settings
        .update_one(
            doc! {"_id": "platform"},
            doc! {"$set": {"settings": mongodb::bson::serialize_to_bson(&settings).unwrap()}},
        )
        .await
        .unwrap();
    let now = period::now_seconds();
    let mut ledger = OwnerBudget::default();
    ledger.reserve(&policy, now).unwrap();
    let row = doc! {
        "_id": owner_budget_key(&owner),
        "document_schema_version": super::super::DOCUMENT_SCHEMA_VERSION,
        "record": mongodb::bson::serialize_to_bson(&ledger).unwrap(),
    };
    store.model_budget.insert_one(&row).await.unwrap();
    let read = store.owner_daily_budget(&owner).await.unwrap().unwrap();
    assert_eq!(read.limit, 1_750);
    assert_eq!(read.available, Some(1_250));
    let other_read = store.owner_daily_budget(&other).await.unwrap().unwrap();
    assert_eq!(other_read.limit, 2_050);
    assert_eq!(other_read.available, None);
    assert_eq!(
        store.model_budget.count_documents(doc! {}).await.unwrap(),
        1
    );
    let after = store
        .model_budget
        .find_one(doc! {"_id": owner_budget_key(&owner)})
        .await
        .unwrap();
    assert_eq!(after, Some(row));
    client.database(&name).drop().await.unwrap();
}
