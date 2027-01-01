use cma_usage::budget::{OperatorAdmissionState, PlatformAdmissionState};
use cma_usage::budget_spend_ledger_rules::*;

#[test]
fn cloud_input_preserves_safe_units_and_the_period_endpoints() {
    let max = (1 << 53) - 1;
    assert!(cloud_observation_input(300, 300, max));
    assert!(!cloud_observation_input(300, 300, max + 1));
    assert!(!cloud_observation_input(301, 300, 0));

    assert!(cloud_observation_period(100, 100, 200));
    assert!(cloud_observation_period(200, 100, 200));
    assert!(!cloud_observation_period(99, 100, 200));
    assert!(!cloud_observation_period(201, 100, 200));
}

#[test]
fn cloud_replay_uses_exact_units_and_keeps_the_period_in_the_key() {
    assert!(matches!(
        cloud_observation_write(None, 0),
        CloudObservationWrite::Insert
    ));
    assert!(matches!(
        cloud_observation_write(Some(197), 197),
        CloudObservationWrite::Replay
    ));
    assert!(matches!(
        cloud_observation_write(Some(197), 196),
        CloudObservationWrite::Conflict
    ));
    let through = "2026-02-01T00:00:00Z";
    let prior = cloud_observation_key("2026-01-01T00:00:00Z", through);
    let current = cloud_observation_key(through, through);
    assert_eq!(
        prior,
        "observation:cloud:2026-01-01T00:00:00Z:2026-02-01T00:00:00Z"
    );
    assert_eq!(
        current,
        "observation:cloud:2026-02-01T00:00:00Z:2026-02-01T00:00:00Z"
    );
}

#[test]
fn cloud_payload_keeps_both_times_units_and_the_settings_revision() {
    let record = cloud_observation_record(71, 98, 103, 13);
    assert_eq!(record.observed_through, 71);
    assert_eq!(record.units, 98);
    assert_eq!(record.recorded_at, 103);
    assert_eq!(record.settings_revision, 13);
}

#[test]
fn settings_and_spend_results_keep_defaults_and_original_fields() {
    assert_eq!(budget_spend_policy::<u8>(None), (None, 0));
    assert_eq!(budget_spend_policy::<u8>(Some((None, 3))), (None, 3));
    assert_eq!(budget_spend_policy(Some((Some(2), 17))), (Some(2), 17));
    assert_eq!(budget_spend_settings_decode::<u8, u8>(None), Ok(None));
    assert_eq!(
        budget_spend_settings_decode::<u8, u8>(Some(Ok(10))),
        Ok(Some(10))
    );
    assert_eq!(budget_spend_settings_decode::<u8, u8>(Some(Err(9))), Err(9));

    let settings = budget_spend_settings_fields(Some(7), 31, false, Err::<u8, _>(9));
    assert_eq!(settings.platform, Some(7));
    assert_eq!(settings.revision, 31);
    assert!(!settings.operator_control);
    assert_eq!(settings.ceilings, Err(9));

    let off = budget_spend_read_state(31, None);
    assert!(!off.metering_enabled);
    assert_eq!(off.settings_revision, 31);
    assert_eq!((off.levels, off.committed, off.ledger), (None, None, None));

    let on = budget_spend_read_state(
        31,
        Some(BudgetSpendEvidence {
            levels: None,
            committed: Some(12),
            ledger: None,
        }),
    );
    assert!(on.metering_enabled);
    assert_eq!(on.settings_revision, 31);
    assert_eq!(on.committed, Some(12));

    let unmetered = budget_spend_admission_state(None, OperatorAdmissionState::Unreadable);
    assert!(!unmetered.configured);
    assert!(unmetered.closed_for_registration());
    let metered = budget_spend_admission_state(
        Some(PlatformAdmissionState {
            configured: true,
            ..Default::default()
        }),
        OperatorAdmissionState::Unreadable,
    );
    assert!(metered.configured);
    assert!(metered.closed_for_registration());
}

#[cfg(feature = "reporting")]
#[tokio::test]
async fn unmetered_reads_keep_independent_registration_limits() {
    use cma_usage::{
        admission::AdmissionCeilings,
        budget_spend_ledger::{read_spend_admission, read_spend_state},
    };

    let (absent, ceilings) = read_spend_admission(None, 120, |_| async {
        panic!("a missing settings row cannot read a period");
    })
    .await
    .unwrap();
    assert!(!absent.configured);
    assert!(!absent.closed_for_registration());
    assert_eq!(ceilings, Ok(AdmissionCeilings::default()));

    let ceilings = AdmissionCeilings {
        registrations: Some(3),
        ..AdmissionCeilings::default()
    };
    let disabled = || {
        budget_spend_settings_fields(
            None,
            19,
            OperatorAdmissionState::Unreadable,
            Ok(ceilings.clone()),
        )
    };
    let (unmetered, observed) = read_spend_admission(Some(disabled()), 120, |_| async {
        panic!("disabled metering cannot read a period for admission");
    })
    .await
    .unwrap();
    assert!(!unmetered.configured);
    assert!(unmetered.closed_for_registration());
    assert_eq!(observed, Ok(ceilings));

    let spend = read_spend_state(
        Some(budget_spend_settings_fields(
            None,
            19,
            OperatorAdmissionState::Unreadable,
            Err(()),
        )),
        120,
        |_| async {
            panic!("disabled metering cannot read a spend period");
        },
    )
    .await
    .unwrap();
    assert!(!spend.metering_enabled);
    assert_eq!(spend.settings_revision, 19);
    assert!(spend.ledger.is_none());
}

#[cfg(feature = "reporting")]
mod mongo {
    use cma_usage::budget::{
        CloudObservation, CloudObservationInput, CloudSpendPolicy, ObservationError,
        PlatformBudgetPolicy, PlatformPeriodLedger,
    };
    use cma_usage::budget_period_storage::PeriodState;
    use cma_usage::budget_spend_ledger::{
        observe_cloud, write_cloud_observation, CloudObservationAttempt, CloudObservationPorts,
        CloudObservationStore, CloudObservationTransaction,
    };
    use cma_usage::budget_transition_rules::BudgetTransitionCommit;
    use mongodb::bson::{doc, Document};
    use mongodb::{Client, ClientSession, Collection};

    const JAN: u64 = 1_767_225_600;
    const FEB: u64 = 1_769_904_000;
    const KEY: &str = "observation:cloud:2026-01-01T00:00:00Z:2026-02-01T00:00:00Z";
    const REVISION: u64 = 7;

    fn decode(row: &Document) -> Result<CloudObservation, CloudObservationAttempt> {
        Ok(
            mongodb::bson::deserialize_from_document(row.get_document("record").unwrap().clone())
                .unwrap(),
        )
    }

    async fn write(
        context: &(Collection<Document>, PlatformBudgetPolicy),
        input: CloudObservationInput,
        now: u64,
        session: &mut ClientSession,
    ) -> Result<(), CloudObservationAttempt> {
        let (rows, policy) = context;
        write_cloud_observation(
            CloudObservationStore {
                rows,
                schema_version: 3,
            },
            input,
            now,
            session,
            CloudObservationPorts {
                read_settings: async |_: &mut ClientSession| {
                    Ok(Some((Some(policy.clone()), REVISION)))
                },
                decode,
                driver_error: |error| panic!("unexpected replica error: {error}"),
                load_period: async |policy: &PlatformBudgetPolicy,
                                    revision,
                                    session: &mut ClientSession| {
                    let read = rows
                        .find_one(doc! {"_id": KEY})
                        .session(session)
                        .await
                        .unwrap()
                        .unwrap();
                    let observation =
                        decode(&read).unwrap_or_else(|_| panic!("invalid observation"));
                    assert_eq!(observation.settings_revision, revision);
                    assert_eq!(observation.observed_through, FEB);
                    let ledger = PlatformPeriodLedger::open(policy, revision).unwrap();
                    Ok(PeriodState {
                        ledger,
                        counters: Some(Vec::new()),
                    })
                },
                fence_settings: async |session: &mut ClientSession| {
                    rows.update_one(
                        doc! {"_id": "synthetic-settings"},
                        doc! {"$inc": {"fences": 1_i64}},
                    )
                    .session(session)
                    .await
                    .unwrap();
                    Ok(())
                },
                save_period: async |state: &PeriodState, session: &mut ClientSession| {
                    let settings = rows
                        .find_one(doc! {"_id": "synthetic-settings"})
                        .session(&mut *session)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(settings.get_i64("fences").unwrap(), 1);
                    rows.insert_one(doc! {"_id": "synthetic-ledger", "record":
                    mongodb::bson::serialize_to_bson(&state.ledger).unwrap()})
                        .session(session)
                        .await
                        .unwrap();
                    Ok(())
                },
            },
        )
        .await
    }

    async fn record(
        client: &Client,
        context: &(Collection<Document>, PlatformBudgetPolicy),
        input: CloudObservationInput,
        now: u64,
    ) -> Result<(), ObservationError> {
        observe_cloud(
            client,
            context,
            2,
            CloudObservationTransaction {
                backoff: async |_| {},
                start: async |session: &mut ClientSession| session.start_transaction().await,
                commit: async |session: &mut ClientSession| {
                    session.commit_transaction().await.unwrap();
                    BudgetTransitionCommit::Committed
                },
                abort: async |session: &mut ClientSession| session.abort_transaction().await,
            },
            |context, session| Box::pin(write(context, input, now, session)),
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn cloud_observation_replay_preserves_original_bytes_and_counter_fence() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let database = client.database(&format!("spend_cloud_{}", uuid::Uuid::new_v4().simple()));
        let rows = database.collection::<Document>("budget");
        rows.insert_one(doc! {"_id": "synthetic-settings", "fences": 0_i64})
            .await
            .unwrap();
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
        assert_eq!(policy.period_bounds().unwrap(), (JAN, FEB));
        let fixture = (rows.clone(), policy);
        let input = CloudObservationInput {
            observed_through: FEB,
            units: 34,
        };
        assert_eq!(record(&client, &fixture, input, FEB + 1).await, Ok(()));
        let original = rows.find_one(doc! {"_id": KEY}).await.unwrap().unwrap();
        assert_eq!(record(&client, &fixture, input, FEB + 2).await, Ok(()));
        assert_eq!(
            record(
                &client,
                &fixture,
                CloudObservationInput { units: 35, ..input },
                FEB + 2
            )
            .await,
            Err(ObservationError::Conflict)
        );
        assert_eq!(
            record(
                &client,
                &fixture,
                CloudObservationInput {
                    observed_through: FEB + 1,
                    ..input
                },
                FEB + 2
            )
            .await,
            Err(ObservationError::Invalid)
        );
        let repeated = rows.find_one(doc! {"_id": KEY}).await.unwrap().unwrap();
        let settings = rows
            .find_one(doc! {"_id": "synthetic-settings"})
            .await
            .unwrap()
            .unwrap();
        let ledger = rows
            .find_one(doc! {"_id": "synthetic-ledger"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);
        database.drop().await.unwrap();

        assert_eq!(repeated, original);
        assert_eq!(original.get_i64("document_schema_version").unwrap(), 3);
        assert_eq!(settings.get_i64("fences").unwrap(), 1);
        let retained = decode(&original).unwrap_or_else(|_| panic!("invalid observation"));
        assert_eq!(
            (
                retained.observed_through,
                retained.units,
                retained.recorded_at,
                retained.settings_revision
            ),
            (FEB, 34, FEB + 1, REVISION)
        );
        let ledger: PlatformPeriodLedger = mongodb::bson::deserialize_from_document(
            ledger.get_document("record").unwrap().clone(),
        )
        .unwrap();
        assert_eq!(ledger.cloud, Some(retained));
    }
}

#[cfg(feature = "reporting")]
#[tokio::test]
async fn missing_and_disabled_admission_keep_their_original_controls() {
    use cma_usage::admission::{AdmissionCeilings, OperatorStop};
    use cma_usage::budget_spend_ledger::read_spend_admission;
    use cma_types::SubjectId;

    let unreadable_period = |_| async { panic!("an absent or disabled policy must not read a period") };
    let default = read_spend_admission(None, 100, unreadable_period).await.unwrap();
    assert_eq!(default.0.operator_control, OperatorAdmissionState::Open);
    assert!(!default.0.configured);
    assert_eq!(default.1, Ok(AdmissionCeilings::default()));

    let stop = OperatorAdmissionState::Stopped(OperatorStop {
        since: 30,
        revision: 2,
        actor: SubjectId::new("owner"),
        reason: "operator stop".into(),
    });
    let ceilings = AdmissionCeilings {
        registrations: Some(0),
        ..AdmissionCeilings::default()
    };
    let disabled = budget_spend_settings_fields(None, 8, stop.clone(), Ok(ceilings.clone()));
    let (admission, actual) = read_spend_admission(Some(disabled), 100, unreadable_period).await.unwrap();
    assert!(!admission.configured);
    assert_eq!(admission.operator_control, stop);
    assert_eq!(actual, Ok(ceilings));

    let disabled = budget_spend_settings_fields(None, 9, OperatorAdmissionState::Unreadable, Err(()));
    let (admission, actual) = read_spend_admission(Some(disabled), 100, unreadable_period).await.unwrap();
    assert_eq!(admission.operator_control, OperatorAdmissionState::Unreadable);
    assert_eq!(actual, Err(()));
}

#[test]
fn cloud_fence_uses_actual_counter_layout_presence() {
    let empty: Vec<u64> = Vec::new();
    assert!(cloud_observation_counter_fence(Some(&empty)));
    assert!(!cloud_observation_counter_fence::<Vec<u64>>(None));
}
