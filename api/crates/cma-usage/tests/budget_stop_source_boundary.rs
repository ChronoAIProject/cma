use cma_usage::{
    budget::{BudgetError, Closure, ClosureReason},
    budget_stop_source_rules::*,
};

#[test]
fn scheduling_hint_keeps_missing_disabled_and_unreadable_distinct() {
    assert!(platform_stop_hint(None));
    assert!(platform_stop_hint(Some(true)));
    assert!(!platform_stop_hint(Some(false)));
    assert_eq!(platform_stop_noted(false), Some(false));
    assert_eq!(platform_stop_noted(true), Some(true));
    assert_eq!(platform_stop_seed::<u8, u8>(Err(7)), None);
    assert_eq!(platform_stop_seed::<u8, u8>(Ok(None)), Some(false));
    assert_eq!(platform_stop_seed::<u8, u8>(Ok(Some(None))), Some(false));
    assert_eq!(platform_stop_seed::<u8, u8>(Ok(Some(Some(3)))), Some(true));
    let settings = budget_stop_settings_fields(None::<u8>, Some(19u64));
    assert_eq!((settings.platform, settings.owner), (None, Some(19)));
}

#[test]
fn cached_stop_checks_the_original_period_and_strict_ttl() {
    assert_eq!(platform_stop_cache_key(Some(("feb", &7)), "feb"), Some(&7));
    assert_eq!(platform_stop_cache_key(Some(("feb", &7)), "mar"), None);
    assert_eq!(platform_stop_cache_age(4, true), Some(true));
    assert_eq!(platform_stop_cache_age(4, false), Some(false));
    assert_eq!(platform_stop_cache_age(5, true), None);
    let positive = platform_stop_cache_entry("feb".to_owned(), true, 17);
    assert_eq!(
        (
            positive.period_key.as_str(),
            positive.closed,
            positive.read_at
        ),
        ("feb", true, 17)
    );
}

#[test]
fn stop_inputs_keep_actual_generation_turn_and_parent_coordinates() {
    let agent = budget_stop_agent_fields("agent", "owner", Some(7), Some(13));
    assert_eq!((agent.id, agent.owner), ("agent", "owner"));
    assert_eq!(
        budget_stop_active_turn(agent.runtime_generation, 7, agent.active_turn),
        Some(13)
    );
    assert_eq!(
        budget_stop_active_turn(agent.runtime_generation, 8, agent.active_turn),
        None
    );
    assert_eq!(budget_stop_active_turn(Some(7), 7, None), None);
    let parent = || StopParentEvidence {
        agent: "agent",
        owner: "owner",
        turn: Some(13),
        settled: false,
    };
    assert!(budget_stop_parent(parent(), "agent", "owner", 13));
    assert!(!budget_stop_parent(parent(), "agent", "wrong", 13));
    assert!(!budget_stop_parent(parent(), "agent", "owner", 14));
    assert!(!budget_stop_parent(
        StopParentEvidence {
            settled: true,
            ..parent()
        },
        "agent",
        "owner",
        13
    ));
    assert_eq!(budget_stop_missing_parent::<u8>(None), None);
    assert_eq!(
        budget_stop_missing_parent(Some(&7)),
        Some(BudgetError::Unavailable)
    );
    assert_eq!(budget_stop_receipt_key("agent", "13"), "stop:agent:13");
}

#[test]
fn owner_exhaustion_and_root_stop_keep_distinct_existing_boundaries() {
    assert!(!budget_stop_owner_exhausted(13, 7, 20));
    assert!(budget_stop_owner_exhausted(13, 8, 20));
    assert!(budget_stop_owner_exhausted(u64::MAX, 1, u64::MAX));
    let warning = Closure {
        reason: ClosureReason::SpendWarning,
        since: 17,
        settings_revision: 3,
        committed_at_entry: 50,
    };
    let stop = Closure {
        reason: ClosureReason::SpendStop,
        ..warning.clone()
    };
    assert!(!budget_stop_root_closed(None));
    assert!(!budget_stop_root_closed(Some(std::slice::from_ref(
        &warning
    ))));
    assert!(budget_stop_root_closed(Some(&[warning, stop])));
}

#[cfg(feature = "reporting")]
mod mongo {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    use cma_types::{AgentId, SubjectId};
    use cma_usage::{
        budget::{
            BudgetError, BudgetStop, Closure, ClosureReason, CloudSpendPolicy,
            PlatformBudgetPolicy, PlatformPeriodLedger,
        },
        budget_period_storage::PeriodState,
        budget_stop_source::{BudgetStopReadCodec, BudgetStopReadStore, BudgetStopSettings},
        budget_stop_source_rules::{
            budget_stop_agent_fields, budget_stop_settings_fields, platform_stop_cache_key,
        },
    };
    use mongodb::{
        bson::{doc, Document},
        Client, Collection,
    };
    use serde::de::DeserializeOwned;

    const RECEIPT: &str = "stop:synthetic-agent:13";
    const START: u64 = 1_767_225_600;

    struct Fixture {
        settings: Collection<Document>,
        rows: Collection<Document>,
        cache: Mutex<Option<(String, bool)>>,
    }

    fn decode<T: DeserializeOwned>(row: &Document) -> Result<T, BudgetError> {
        let record = row.get("record").ok_or(BudgetError::Unavailable)?;
        mongodb::bson::deserialize_from_bson(record.clone()).map_err(|_| BudgetError::Unavailable)
    }

    fn decode_settings(
        document: &Document,
        _: Option<&SubjectId>,
    ) -> Result<BudgetStopSettings, BudgetError> {
        Ok(budget_stop_settings_fields(
            Some(decode::<PlatformBudgetPolicy>(document)?),
            None,
        ))
    }

    fn period_key(start: u64) -> String {
        format!("platform:{start}")
    }

    async fn poll(
        fixture: &Fixture,
        generation: u64,
        authorize: impl AsyncFnOnce(&str) -> Result<bool, BudgetError>,
    ) -> Result<Option<BudgetStop>, BudgetError> {
        BudgetStopReadStore {
            settings: &fixture.settings,
            rows: &fixture.rows,
            schema_version: 3,
            note_enabled: |_| {},
            cached_stop: |key: &str| {
                platform_stop_cache_key(
                    fixture
                        .cache
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|(period, closed)| (period.as_str(), closed)),
                    key,
                )
                .copied()
            },
            remember_stop: |period, closed| {
                *fixture.cache.lock().unwrap() = Some((period, closed));
            },
        }
        .stop_requested(
            BudgetStopReadCodec {
                decode_settings,
                decode_period: decode,
                decode_reason: decode,
                decode_turn: decode,
                decode_owner: decode,
                period_key,
                owner_key: |owner| format!("owner:{owner}"),
            },
            generation,
            START + 20,
            async {
                Ok(Some(budget_stop_agent_fields(
                    AgentId("synthetic-agent".into()),
                    SubjectId::new("synthetic-owner"),
                    Some(7),
                    Some(13),
                )))
            },
            authorize,
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn cached_stop_requires_authority_and_receipt_uses_first_writer_reason() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let database = client.database(&format!("stop_source_{}", uuid::Uuid::new_v4().simple()));
        let fixture = Fixture {
            settings: database.collection("settings"),
            rows: database.collection("budget"),
            cache: Mutex::default(),
        };
        let policy = PlatformBudgetPolicy {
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
        };
        fixture.settings.insert_one(doc! {"_id": "platform", "record": mongodb::bson::serialize_to_bson(&policy).unwrap()})
            .await.unwrap();
        let mut ledger = PlatformPeriodLedger::open(&policy, 1).unwrap();
        ledger.closures.push(Closure {
            reason: ClosureReason::SpendStop,
            since: START,
            settings_revision: 1,
            committed_at_entry: 9_000,
        });
        let row = PeriodState::from(ledger.clone())
            .document(3, period_key)
            .unwrap();
        fixture.rows.insert_one(row).await.unwrap();

        let authorities = AtomicUsize::new(0);
        let unauthorized = poll(&fixture, 7, async |key: &str| {
            assert_eq!(key, RECEIPT);
            authorities.fetch_add(1, Ordering::Relaxed);
            Ok(false)
        })
        .await
        .unwrap();
        assert!(unauthorized.is_none());
        assert!(fixture
            .rows
            .find_one(doc! {"_id": RECEIPT})
            .await
            .unwrap()
            .is_none());

        ledger.closures.clear();
        fixture
            .rows
            .replace_one(
                doc! {"_id": period_key(START)},
                PeriodState::from(ledger.clone())
                    .document(3, period_key)
                    .unwrap(),
            )
            .await
            .unwrap();
        let stale_generation = poll(&fixture, 8, async |_: &str| {
            panic!("a stale generation cannot reach the authority fence")
        })
        .await
        .unwrap();
        assert!(stale_generation.is_none());
        let stale_cache = poll(&fixture, 7, async |key: &str| {
            assert_eq!(key, RECEIPT);
            authorities.fetch_add(1, Ordering::Relaxed);
            Ok(false)
        })
        .await
        .unwrap();
        assert!(stale_cache.is_none());
        assert_eq!(authorities.load(Ordering::Relaxed), 2);
        assert!(fixture
            .rows
            .find_one(doc! {"_id": RECEIPT})
            .await
            .unwrap()
            .is_none());

        // Read a fresh durable positive now. The race test is independent of a wall-clock TTL.
        ledger.closures.push(Closure {
            reason: ClosureReason::SpendStop,
            since: START,
            settings_revision: 1,
            committed_at_entry: 9_000,
        });
        fixture
            .rows
            .replace_one(
                doc! {"_id": period_key(START)},
                PeriodState::from(ledger).document(3, period_key).unwrap(),
            )
            .await
            .unwrap();
        *fixture.cache.lock().unwrap() = None;
        let raced =
            poll(&fixture, 7, async |key: &str| {
                // A different authority won after our initial receipt read.
                fixture.rows.insert_one(doc! {"_id": key, "document_schema_version": 3_i64,
                "record": mongodb::bson::serialize_to_bson(&BudgetError::OwnerExhausted).unwrap()})
                .await.unwrap();
                Ok(true)
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raced.reason, BudgetError::OwnerExhausted);
        assert_eq!(raced.runtime_generation, 7);
        assert_eq!(raced.turn_sequence, 13);

        fixture
            .settings
            .delete_one(doc! {"_id": "platform"})
            .await
            .unwrap();
        let retained = poll(&fixture, 7, async |_: &str| {
            panic!("an existing receipt is returned before calculating a new decision")
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(retained.reason, BudgetError::OwnerExhausted);
        assert_eq!(
            fixture
                .rows
                .count_documents(doc! {"_id": RECEIPT})
                .await
                .unwrap(),
            1
        );
        database.drop().await.unwrap();
    }
}
