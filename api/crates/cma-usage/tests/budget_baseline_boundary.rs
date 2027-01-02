use cma_usage::budget::{BudgetError, BudgetPolicy};
use cma_usage::budget_baseline_rules::{budget_baseline_next_row, budget_baseline_spend};

fn policy() -> BudgetPolicy {
    BudgetPolicy {
        owner_day_limit: 20_000,
        turn_limit: 1000,
        max_calls_per_turn: 5,
        day_timezone: "UTC".into(),
        input_token_units: 3,
        output_token_units: 5,
        max_unobserved_units: 10,
        usage_timeout_seconds: 60,
    }
}

#[test]
fn only_1024_retained_agents_can_be_decoded() {
    assert_eq!(budget_baseline_next_row(0), Some(1));
    assert_eq!(budget_baseline_next_row(1023), Some(1024));
    assert_eq!(budget_baseline_next_row(1024), None);
    assert_eq!(budget_baseline_next_row(u16::MAX), None);
}

#[test]
fn both_observed_prices_contribute_within_the_signed_cap() {
    let policy = policy();
    let max = i64::MAX as u64;
    assert_eq!(
        budget_baseline_spend(&policy, max - 31, Some((2, 5))),
        Ok(max)
    );
    assert_eq!(
        budget_baseline_spend(&policy, max - 30, Some((2, 5))),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        budget_baseline_spend(&policy, 0, Some((u64::MAX, 0))),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(budget_baseline_spend(&policy, 8, None), Ok(8));
}

#[cfg(feature = "reporting")]
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_bootstrap_filters_rows_and_refuses_a_1025th_agent_before_decoding() {
    use cma_types::SubjectId;
    use cma_usage::budget_baseline::{recorded_owner_usage, BudgetBaselineError};
    use mongodb::bson::{doc, Document};
    use mongodb::Client;

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("budget_baseline_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let agents = database.collection::<Document>("agents");
    agents
        .insert_many([
            doc! {"owner": "retained-owner", "input": 2_i64, "output": 5_i64},
            doc! {"owner": "retained-owner", "input": 4_i64, "output": 1_i64},
            doc! {"owner": "retained-owner"},
            doc! {"owner": "another-owner", "input": 99_i64, "output": 99_i64},
        ])
        .await
        .unwrap();
    agents
        .insert_many((0..1025).map(|index| doc! {"owner": "overflow-owner", "row": index}))
        .await
        .unwrap();

    let policy = policy();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let baseline = recorded_owner_usage(
        &agents,
        &SubjectId::new("retained-owner"),
        &policy,
        1_798_848_000,
        &mut session,
        |row| {
            assert_eq!(row.get_str("owner").unwrap(), "retained-owner");
            Ok::<_, ()>(
                row.get_i64("input")
                    .ok()
                    .zip(row.get_i64("output").ok())
                    .map(|(input, output)| (input as u64, output as u64)),
            )
        },
    )
    .await;
    session.abort_transaction().await.unwrap();

    session.start_transaction().await.unwrap();
    let mut decoded = 0;
    let capped = recorded_owner_usage(
        &agents,
        &SubjectId::new("overflow-owner"),
        &policy,
        1_798_848_000,
        &mut session,
        |_| {
            decoded += 1;
            Ok::<_, ()>(None)
        },
    )
    .await;
    session.abort_transaction().await.unwrap();
    database.drop().await.unwrap();

    let Ok(baseline) = baseline else {
        panic!("the owner's retained cumulative usage must initialize");
    };
    assert_eq!(baseline.token_units, Some([3, 5]));
    assert_eq!((baseline.spent, baseline.reserved), (48, 0));
    assert!(matches!(
        capped,
        Err(BudgetBaselineError::Budget(BudgetError::Unavailable))
    ));
    assert_eq!(decoded, 1024);
}
