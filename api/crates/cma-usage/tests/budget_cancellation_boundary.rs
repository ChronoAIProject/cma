use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_usage::budget_cancellation_rules::{
    budget_cancellation_admitted, budget_cancellation_balance, budget_cancellation_plan,
    BudgetCancellationPlan, BudgetCancellationReservation,
};

#[test]
fn terminal_status_and_missing_dispatch_are_required() {
    use AgentResponseStatus::*;
    for status in [Completed, Failed, Cancelled] {
        assert!(budget_cancellation_admitted::<u8>(status, None));
        assert!(!budget_cancellation_admitted(status, Some(&7u8)));
    }
    for status in [Queued, InProgress, WaitingAction] {
        assert!(!budget_cancellation_admitted::<u8>(status, None));
    }
}

#[test]
fn release_plan_preserves_original_liability_and_coordinates() {
    let retained = || BudgetCancellationReservation {
        settled: false,
        sequence: None,
        agent: "agent-one",
        units: 34,
        period_start: Some(1230),
        period_shard: Some(7),
    };
    assert!(matches!(
        budget_cancellation_plan(retained(), "agent-one"),
        BudgetCancellationPlan::Release {
            units: 34,
            period_start: Some(1230),
            period_shard: Some(7)
        }
    ));
    assert!(matches!(
        budget_cancellation_plan(retained(), "agent-two"),
        BudgetCancellationPlan::Unavailable
    ));
    assert!(matches!(
        budget_cancellation_plan(
            BudgetCancellationReservation {
                sequence: Some(0),
                ..retained()
            },
            "agent-one"
        ),
        BudgetCancellationPlan::Unavailable
    ));
    assert!(matches!(
        budget_cancellation_plan(
            BudgetCancellationReservation {
                settled: true,
                sequence: Some(0),
                ..retained()
            },
            "different-agent"
        ),
        BudgetCancellationPlan::Skip
    ));
}

#[test]
fn owner_balance_subtraction_refuses_underflow() {
    assert_eq!(budget_cancellation_balance(0, 0), Some(0));
    assert_eq!(budget_cancellation_balance(100, 97), Some(3));
    assert_eq!(budget_cancellation_balance(100, 100), Some(0));
    assert_eq!(budget_cancellation_balance(100, 101), None);
    assert_eq!(budget_cancellation_balance(u64::MAX, 0), Some(u64::MAX));
}

#[cfg(feature = "reporting")]
mod mongo {
    use super::AgentResponseStatus;
    use cma_types::{AgentId, SubjectId};
    use cma_usage::budget::{BudgetError, BudgetPolicy, OwnerBudget, TurnReservation};
    use cma_usage::budget_cancellation::{
        release_unexecuted, BudgetCancellationCommand, BudgetCancellationPorts,
    };
    use cma_usage::budget_counter_rules::BudgetCounterChange;
    use cma_usage::budget_parent::TurnRecord;
    use mongodb::bson::{doc, Document};
    use mongodb::{Client, ClientSession, Collection};
    use serde::{de::DeserializeOwned, Serialize};

    const RELEASE_UNITS: i64 = 34;

    fn decode<T: DeserializeOwned>(row: &Document) -> Result<T, BudgetError> {
        let record = row.get_document("record").unwrap().clone();
        Ok(mongodb::bson::deserialize_from_document(record).unwrap())
    }

    async fn save<T: Serialize>(
        rows: &Collection<Document>,
        key: &str,
        record: &T,
        session: &mut ClientSession,
    ) -> Result<(), BudgetError> {
        rows.replace_one(
            doc! {"_id": key},
            doc! {"_id": key, "record": mongodb::bson::serialize_to_bson(record).unwrap()},
        )
        .session(session)
        .await
        .unwrap();
        Ok(())
    }

    async fn attempt(
        rows: &Collection<Document>,
        session: &mut ClientSession,
        agent: &AgentId,
        dispatch: Option<&u8>,
    ) -> Result<(), BudgetError> {
        release_unexecuted(
            rows,
            BudgetCancellationCommand {
                status: AgentResponseStatus::Cancelled,
                dispatch,
                command_id: "synthetic",
                agent,
            },
            session,
            BudgetCancellationPorts {
                command_key: |command| format!("command:{command}"),
                decode_owner: decode,
                decode_turn: decode,
                mirror: async |period_start,
                               period_shard,
                               change: BudgetCounterChange,
                               session: &mut ClientSession| {
                    assert_eq!((period_start, period_shard), (Some(1230), Some(7)));
                    assert_eq!((change.retained, change.released, change.debit), (0, 34, 0));
                    rows.update_one(
                        doc! {"_id": "period:1230:7"},
                        doc! {"$inc": {"released": RELEASE_UNITS}},
                    )
                    .session(&mut *session)
                    .await
                    .unwrap();
                    Ok(())
                },
                save_owner: async |key: &str, owner: &OwnerBudget, session: &mut ClientSession| {
                    let period = rows
                        .find_one(doc! {"_id": "period:1230:7"})
                        .session(&mut *session)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(period.get_i64("released").unwrap(), RELEASE_UNITS);
                    save(rows, key, owner, session).await
                },
                save_turn: async |key: &str, record: &TurnRecord, session: &mut ClientSession| {
                    let owner = rows
                        .find_one(doc! {"_id": "owner:synthetic-owner"})
                        .session(&mut *session)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(decode::<OwnerBudget>(&owner).unwrap().reserved, 6);
                    save(rows, key, record, session).await
                },
                budget_error: |error| error,
                driver_error: |error| panic!("unexpected test database error: {error}"),
            },
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn cancellation_refuses_other_agent_and_releases_original_reservation_once() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let database = client.database(&format!(
            "budget_cancellation_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let rows = database.collection::<Document>("budget");
        let agent = AgentId("synthetic-agent".into());
        let owner = SubjectId::new("synthetic-owner");
        let policy = BudgetPolicy {
            owner_day_limit: 100,
            turn_limit: 34,
            max_calls_per_turn: 5,
            day_timezone: "UTC".into(),
            input_token_units: 3,
            output_token_units: 5,
            max_unobserved_units: 10,
            usage_timeout_seconds: 60,
        };
        let record = TurnRecord {
            owner,
            agent_id: agent.clone(),
            turn_sequence: None,
            runtime_generation: None,
            reservation: TurnReservation::new(policy, 1230),
            period_start: Some(1230),
            period_shard: Some(7),
            certification: None,
        };
        rows.insert_many([
            doc! {"_id": "command:synthetic", "record": mongodb::bson::serialize_to_bson(&record).unwrap()},
            doc! {"_id": "owner:synthetic-owner", "record": mongodb::bson::serialize_to_bson(&OwnerBudget {
                reserved: 40, spent: 13, ..OwnerBudget::default()
            }).unwrap()},
            doc! {"_id": "period:1230:7", "released": 0_i64},
        ])
        .await
        .unwrap();

        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        assert_eq!(
            attempt(&rows, &mut session, &AgentId("different-agent".into()), None).await,
            Err(BudgetError::Unavailable)
        );
        session.abort_transaction().await.unwrap();

        session.start_transaction().await.unwrap();
        assert_eq!(attempt(&rows, &mut session, &agent, Some(&7)).await, Ok(()));
        session.commit_transaction().await.unwrap();
        let before = rows
            .find_one(doc! {"_id": "period:1230:7"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(before.get_i64("released").unwrap(), 0);

        for _ in 0..2 {
            session.start_transaction().await.unwrap();
            assert_eq!(attempt(&rows, &mut session, &agent, None).await, Ok(()));
            session.commit_transaction().await.unwrap();
        }

        let owner = rows
            .find_one(doc! {"_id": "owner:synthetic-owner"})
            .await
            .unwrap()
            .unwrap();
        let command = rows
            .find_one(doc! {"_id": "command:synthetic"})
            .await
            .unwrap()
            .unwrap();
        let period = rows
            .find_one(doc! {"_id": "period:1230:7"})
            .await
            .unwrap()
            .unwrap();
        database.drop().await.unwrap();

        assert_eq!(period.get_i64("released").unwrap(), RELEASE_UNITS);
        let owner = decode::<OwnerBudget>(&owner).unwrap();
        assert_eq!((owner.spent, owner.reserved), (13, 6));
        let command = decode::<TurnRecord>(&command).unwrap();
        assert!(command.reservation.settled);
        assert_eq!(command.reservation.reserved_units, 34);
        assert_eq!(command.agent_id, agent);
    }
}
