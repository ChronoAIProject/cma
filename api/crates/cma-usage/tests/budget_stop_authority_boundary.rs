use cma_usage::budget::{BudgetError, Closure, ClosureReason};
use cma_usage::budget_stop_authority_rules::*;
use cma_usage::budget_transition_rules::BudgetTransitionCommit;

fn closure(reason: ClosureReason) -> Closure {
    Closure {
        reason,
        since: 120,
        settings_revision: 7,
        committed_at_entry: 80,
    }
}

#[test]
fn only_a_retained_stop_can_fence_the_settings_revision() {
    let warning = [closure(ClosureReason::SpendWarning)];
    let stop = [closure(ClosureReason::SpendStop)];
    assert!(matches!(
        budget_stop_settings_fence(None, 19),
        BudgetStopSettingsFence::NoStop
    ));
    assert!(matches!(
        budget_stop_settings_fence(Some((&warning, 8)), u64::MAX),
        BudgetStopSettingsFence::NoStop
    ));
    assert!(matches!(
        budget_stop_settings_fence(Some((&stop, 8)), 19),
        BudgetStopSettingsFence::Write {
            settings: 19,
            period: 8
        }
    ));
    assert!(matches!(
        budget_stop_settings_fence(Some((&stop, 8)), u64::MAX),
        BudgetStopSettingsFence::Unavailable
    ));
}

#[test]
fn a_policy_read_preserves_the_exact_enabled_snapshot() {
    assert_eq!(budget_stop_enabled_policy::<u8>(None), None);
    assert_eq!(budget_stop_enabled_policy::<u8>(Some((None, 9))), None);
    assert_eq!(
        budget_stop_enabled_policy(Some((Some(17u8), 9))),
        Some((17, 9))
    );
}

#[test]
fn period_fence_requires_exactly_one_settings_match() {
    for matched in [0, 2] {
        assert!(matches!(
            budget_stop_period_fence(matched, u64::MAX),
            BudgetStopPeriodFence::NoStop
        ));
    }
    assert!(matches!(
        budget_stop_period_fence(1, u64::MAX),
        BudgetStopPeriodFence::Unavailable
    ));
    assert!(matches!(
        budget_stop_period_fence(1, 8),
        BudgetStopPeriodFence::Write(8)
    ));
}

#[test]
fn receipt_requires_both_fences_and_pins_the_reason() {
    assert_eq!(budget_stop_receipt_reason(false), None);
    assert_eq!(
        budget_stop_receipt_reason(true),
        Some(BudgetError::PlatformExhausted)
    );
}

#[test]
fn only_a_confirmed_retry_commit_starts_again() {
    assert!(matches!(
        budget_stop_receipt_commit(BudgetTransitionCommit::Committed),
        BudgetStopReceiptCommit::Recorded
    ));
    assert!(matches!(
        budget_stop_receipt_commit(BudgetTransitionCommit::Retry),
        BudgetStopReceiptCommit::Retry
    ));
    assert!(matches!(
        budget_stop_receipt_commit(BudgetTransitionCommit::Unknown),
        BudgetStopReceiptCommit::Unavailable
    ));
    assert!(matches!(
        budget_stop_receipt_commit(BudgetTransitionCommit::Failed),
        BudgetStopReceiptCommit::Unavailable
    ));
}

#[cfg(feature = "reporting")]
mod mongo {
    use super::closure;
    use cma_usage::budget::{
        BudgetError, ClosureReason, CloudSpendPolicy, PlatformBudgetPolicy, PlatformPeriodLedger,
    };
    use cma_usage::budget_period_storage::{self, PeriodState};
    use cma_usage::budget_stop_authority::{
        fence_platform_stop, record_platform_stop_receipt, write_platform_stop_receipt,
        PlatformStopStore, PlatformStopTransaction,
    };
    use cma_usage::budget_transition_rules::BudgetTransitionCommit;
    use mongodb::bson::{doc, Document};
    use mongodb::{Client, ClientSession, Collection};

    fn key(start: u64) -> String {
        format!("period:{start}")
    }

    fn policy() -> PlatformBudgetPolicy {
        PlatformBudgetPolicy {
            period_cap: 10_000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2026-02-01T00:00:00Z".into(),
            warning_percent: 75,
            stop_percent: 90,
            protected_reserve: 0,
            lag_allowance: 0,
            cloud: Some(CloudSpendPolicy {
                run_rate_units_per_day: 10,
                max_observation_age_seconds: 3600,
            }),
        }
    }

    async fn find(
        rows: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> mongodb::error::Result<Option<Document>> {
        assert!(!snapshot);
        rows.find_one(filter).session(session).await
    }

    async fn record(
        client: &Client,
        store: PlatformStopStore<'_>,
        settings_revision: u64,
        stale_period: bool,
    ) -> Result<bool, BudgetError> {
        record_platform_stop_receipt(
            client,
            &(store, settings_revision, stale_period),
            "stop:synthetic-agent:3",
            2,
            PlatformStopTransaction {
                backoff: async |_| {},
                start: async |session: &mut ClientSession| session.start_transaction().await,
                commit: async |session: &mut ClientSession| {
                    session.commit_transaction().await.unwrap();
                    BudgetTransitionCommit::Committed
                },
                abort: async |session: &mut ClientSession| session.abort_transaction().await,
            },
            |&(store, settings_revision, stale_period), key_value, session| {
                Box::pin(write_platform_stop_receipt(
                    store,
                    key_value,
                    session,
                    async move |session: &mut ClientSession| {
                        fence_platform_stop(
                            store,
                            session,
                            async |_| Ok(Some((Some(policy()), settings_revision))),
                            async |start, session: &mut ClientSession| {
                                let state = budget_period_storage::read_root(
                                    store.rows,
                                    start,
                                    session,
                                    key,
                                    find,
                                    |row| {
                                        mongodb::bson::deserialize_from_document(
                                            row.get_document("record")?.clone(),
                                        )
                                    },
                                )
                                .await
                                .map_err(|_| BudgetError::Unavailable)?;
                                Ok(state.map(|state| {
                                    let mut ledger = state.ledger;
                                    if stale_period {
                                        ledger.revision -= 1;
                                    }
                                    ledger
                                }))
                            },
                            key,
                            |error| error,
                            |_| BudgetError::Unavailable,
                        )
                        .await
                    },
                    |error| error,
                    |_| BudgetError::Unavailable,
                ))
            },
            |_| None,
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn stop_receipt_requires_both_actual_revision_writes_and_stays_insert_only() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let name = format!("budget_stop_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let settings = database.collection::<Document>("settings");
        let rows = database.collection::<Document>("budget");
        let store = PlatformStopStore {
            settings: &settings,
            rows: &rows,
            schema_version: 1,
        };
        settings
            .insert_one(
                doc! {"_id": "platform", "document_schema_version": 1_i64, "revision": 7_i64},
            )
            .await
            .unwrap();
        let mut ledger = PlatformPeriodLedger::open(&policy(), 7).unwrap();
        ledger.revision = 3;
        ledger.closures.push(closure(ClosureReason::SpendWarning));
        let period_key = key(ledger.period_start);
        rows.insert_one(PeriodState::from(ledger.clone()).document(1, key).unwrap())
            .await
            .unwrap();
        assert_eq!(record(&client, store, 7, false).await, Ok(false));

        ledger.closures.push(closure(ClosureReason::SpendStop));
        rows.replace_one(
            doc! {"_id": &period_key},
            PeriodState::from(ledger).document(1, key).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(record(&client, store, 6, false).await, Ok(false));
        assert_eq!(record(&client, store, 7, true).await, Ok(false));
        let unfenced = settings
            .find_one(doc! {"_id": "platform"})
            .await
            .unwrap()
            .unwrap();
        assert!(!unfenced.contains_key("platform_stop_fence"));
        assert_eq!(
            rows.count_documents(doc! {"_id": "stop:synthetic-agent:3"})
                .await
                .unwrap(),
            0
        );

        assert_eq!(record(&client, store, 7, false).await, Ok(true));
        let original = rows
            .find_one(doc! {"_id": "stop:synthetic-agent:3"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record(&client, store, 7, false).await, Ok(true));
        let repeated = rows
            .find_one(doc! {"_id": "stop:synthetic-agent:3"})
            .await
            .unwrap()
            .unwrap();
        let settings = settings
            .find_one(doc! {"_id": "platform"})
            .await
            .unwrap()
            .unwrap();
        let period = rows
            .find_one(doc! {"_id": period_key})
            .await
            .unwrap()
            .unwrap();
        database.drop().await.unwrap();

        assert_eq!(original, repeated);
        assert_eq!(original.get_i64("document_schema_version").unwrap(), 1);
        assert_eq!(
            original.get("record").unwrap(),
            &mongodb::bson::serialize_to_bson(&BudgetError::PlatformExhausted).unwrap()
        );
        assert_eq!(settings.get_i64("platform_stop_fence").unwrap(), 2);
        assert_eq!(period.get_i64("platform_stop_fence").unwrap(), 2);
    }
}
