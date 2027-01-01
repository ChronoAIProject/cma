//! Supply the original settings codec and guarded MongoDB effects to Usage.

use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::budget_spend_ledger::{
    self as usage, BudgetSpendSettings, CloudObservationAttempt, CloudObservationPorts,
    CloudObservationStore, CloudObservationTransaction,
};
use cma_usage::budget_spend_ledger_rules::{budget_spend_settings_fields, cloud_observation_input};
use cma_usage::budget_transition_rules::budget_transition_aborted_error;
use layer2_core::budget::{
    BudgetError, CloudObservationInput, Evaluation, ObservationError, PlatformAdmissionState,
    PlatformBudgetPolicy, PlatformSpendLedger, PlatformSpendState,
};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection, Database};

use super::period::{ensure_period_row, load_or_open, read_snapshot, save_period, snapshot};
use super::stop_authority::platform_stop_commit_outcome;
use super::{decode, ApplyError, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

#[path = "evaluation_ports.rs"]
mod evaluation;

impl MongoSandboxStore {
    // formal: blocked — MongoDB Collection and ClientSession carry the original configured counter layout to budget_period_root_identity. | distributed_counters_fence_late_usage_and_cloud_corrections_against_admission
    pub(super) async fn period_ledger(
        &self,
        period_start: u64,
    ) -> Result<Option<super::period_storage::PeriodState>, BudgetError> {
        super::period_storage::read_plain(
            &self.model_budget,
            period_start,
            self.platform_counter_shards,
        )
        .await
    }

    // formal: blocked — MongoDB collection reads and the Usage budget_spend_policy rule feed the existing fenced evaluation. | stale_evaluator_cannot_close_after_observation_correction
    pub(crate) async fn evaluate_period(
        &self,
        now: u64,
    ) -> Result<Option<Evaluation>, BudgetError> {
        usage::evaluate_spend(
            usage::read_spend_settings(&self.budget_settings, decode_spend_settings).await?,
            now,
            async |platform: &PlatformBudgetPolicy, revision| {
                ensure_period_row(&self.model_budget, platform, revision).await
            },
            |start| self.period_ledger(start),
            async |platform: &PlatformBudgetPolicy, revision, read, observed_at| {
                self.persist_evaluation(platform, revision, read, observed_at)
                    .await
            },
        )
        .await
    }
}

// formal: blocked — MongoDB BSON Document decoding projects the retained fields through budget_spend_settings_fields. | spend_registration_reads_the_original_disabled_settings
fn decode_spend_settings(document: &Document) -> Result<BudgetSpendSettings, BudgetError> {
    snapshot(document, None).map(|parsed| {
        budget_spend_settings_fields(
            parsed.platform,
            parsed.revision,
            parsed.operator_control,
            parsed.ceilings,
        )
    })
}

pub(crate) struct RegistrationReader {
    settings: Collection<Document>,
    budget: Collection<Document>,
    counter_shards: bool,
}

impl RegistrationReader {
    // formal: blocked — MongoDB Database and Collection supply the original majority handles for the existing Usage admission read. | spend_registration_reads_the_original_disabled_settings
    pub(in crate::store) fn new(database: &Database, counter_shards: bool) -> Self {
        use crate::store::durability::majority_collection;
        Self {
            settings: majority_collection(database, crate::store::settings::SETTINGS),
            budget: majority_collection(database, super::COLLECTION),
            counter_shards,
        }
    }
}

#[async_trait::async_trait]
impl crate::auth::registration::RegistrationPolicy for RegistrationReader {
    // formal: blocked — RegistrationPolicy is an async trait and receives the original settings result through budget_spend_admission_settings. | spend_registration_reads_the_original_disabled_settings
    async fn admission_snapshot(
        &self,
        now: u64,
    ) -> Result<crate::auth::registration::RegistrationAdmission, BudgetError> {
        read_admission_snapshot(&self.settings, &self.budget, self.counter_shards, now).await
    }
}

// formal: blocked — MongoDB collection reads supply the original settings and period to budget_spend_admission_settings. | spend_registration_reads_the_original_disabled_settings
async fn read_admission_snapshot(
    settings: &Collection<Document>,
    budget: &Collection<Document>,
    counter_shards: bool,
    now: u64,
) -> Result<crate::auth::registration::RegistrationAdmission, BudgetError> {
    usage::read_spend_admission(
        usage::read_spend_settings(settings, decode_spend_settings).await?,
        now,
        |start| super::period_storage::read_plain(budget, start, counter_shards),
    )
    .await
}

#[async_trait::async_trait]
impl PlatformSpendLedger for MongoSandboxStore {
    // formal: blocked — PlatformSpendLedger is an async trait and projects the state returned by the Usage admission read. | spend_registration_reads_the_original_disabled_settings
    async fn admission_state(&self, now: u64) -> Result<PlatformAdmissionState, BudgetError> {
        self.admission_snapshot(now).await.map(|(state, _)| state)
    }

    // formal: blocked — PlatformSpendLedger is an async trait and forwards the original settings to budget_spend_admission_settings. | spend_registration_reads_the_original_disabled_settings
    async fn admission_snapshot(
        &self,
        now: u64,
    ) -> Result<crate::auth::registration::RegistrationAdmission, BudgetError> {
        read_admission_snapshot(
            &self.budget_settings,
            &self.model_budget,
            self.platform_counter_shards,
            now,
        )
        .await
    }

    // formal: blocked — MongoDB read results supply the original settings, period and accounting evidence to budget_spend_read_state. | distributed_counters_fence_late_usage_and_cloud_corrections_against_admission
    async fn spend_state(&self, now: u64) -> Result<PlatformSpendState, BudgetError> {
        usage::read_spend_state(
            usage::read_spend_settings(&self.budget_settings, decode_spend_settings).await?,
            now,
            |start| self.period_ledger(start),
        )
        .await
    }

    // formal: blocked — The platform Tokio lock and MongoDB guarded transaction apply cloud_observation_input and the tested commit conversion. | distributed_counters_fence_late_usage_and_cloud_corrections_against_admission
    async fn record_cloud_observation(
        &self,
        input: CloudObservationInput,
        now: u64,
    ) -> Result<PlatformSpendState, ObservationError> {
        if !cloud_observation_input(input.observed_through, now, input.units) {
            return Err(ObservationError::Invalid);
        }
        {
            let _platform = self.platform_write_guard().await;
            usage::observe_cloud(
                &self.client,
                self,
                TRANSACTION_ATTEMPTS,
                CloudObservationTransaction {
                    backoff: crate::store::contention::backoff,
                    start: start_transaction,
                    commit: async |session: &mut ClientSession| {
                        platform_stop_commit_outcome(commit_transaction(session).await)
                    },
                    abort: async |session: &mut ClientSession| session.abort_guarded().await,
                },
                |store, session| Box::pin(write_cloud_in(store, input, now, session)),
            )
            .await?;
        }
        self.spend_state(now)
            .await
            .map_err(|_| ObservationError::Unavailable)
    }
}

// formal: blocked — MongoDB BSON and the original ClientSession execute the checked cloud_observation_write and counter fence. | distributed_counters_fence_late_usage_and_cloud_corrections_against_admission
async fn write_cloud_in(
    store: &MongoSandboxStore,
    input: CloudObservationInput,
    now: u64,
    session: &mut ClientSession,
) -> Result<(), CloudObservationAttempt> {
    usage::write_cloud_observation(
        CloudObservationStore {
            rows: &store.model_budget,
            schema_version: DOCUMENT_SCHEMA_VERSION,
        },
        input,
        now,
        session,
        CloudObservationPorts {
            read_settings: async |session: &mut ClientSession| {
                read_snapshot(&store.budget_settings, None, session)
                    .await
                    .map(|snapshot| snapshot.map(|value| (value.platform, value.revision)))
                    .map_err(cloud_attempt)
            },
            decode: |row| decode(row).map_err(cloud_attempt),
            driver_error: |error| cloud_attempt(ApplyError::Driver(error)),
            load_period: async |platform: &PlatformBudgetPolicy,
                                revision,
                                session: &mut ClientSession| {
                load_or_open(store, platform, revision, session)
                    .await
                    .map(|(state, _)| state)
                    .map_err(cloud_attempt)
            },
            fence_settings: async |session: &mut ClientSession| {
                super::period::fence_settings(
                    &store.budget_settings,
                    "platform_counter_increase_fence",
                    session,
                )
                .await
                .map_err(cloud_attempt)
            },
            save_period: async |state: &super::period_storage::PeriodState,
                                session: &mut ClientSession| {
                save_period(store, state, session)
                    .await
                    .map_err(cloud_attempt)
            },
        },
    )
    .await
}

// formal: blocked — MongoDB driver error kinds and labels supply the actual values to budget_transition_aborted_error. | cloud_observation_attempt_bounds_driver_retry
fn cloud_attempt(error: ApplyError) -> CloudObservationAttempt {
    if let ApplyError::Driver(error) = error {
        let transient = is_transient(&error);
        if budget_transition_aborted_error(transient, !transient && is_duplicate_key(&error))
            .is_some()
        {
            return CloudObservationAttempt::Retry;
        }
    }
    CloudObservationAttempt::Refused(ObservationError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::registration::RegistrationPolicy;
    use cma_usage::budget::OperatorAdmissionState;
    use mongodb::bson::doc;

    #[test]
    fn cloud_observation_attempt_bounds_driver_retry() {
        use mongodb::error::{CommandError, Error, ErrorKind};

        // MongoDB names server error code 11000 DuplicateKey.
        let command: CommandError = mongodb::bson::deserialize_from_document(
            doc! {"code": 11000_i32, "codeName": "DuplicateKey", "errmsg": "duplicate key"},
        )
        .unwrap();
        let duplicate = Error::from(ErrorKind::Command(command));
        assert!(matches!(
            cloud_attempt(ApplyError::Driver(duplicate)),
            CloudObservationAttempt::Retry
        ));
        assert!(matches!(
            cloud_attempt(ApplyError::Driver(Error::custom("other driver error"))),
            CloudObservationAttempt::Refused(ObservationError::Unavailable)
        ));
        assert!(matches!(
            cloud_attempt(super::super::domain(BudgetError::Unavailable)),
            CloudObservationAttempt::Refused(ObservationError::Unavailable)
        ));
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn spend_registration_reads_the_original_disabled_settings() {
        let client =
            mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
                .await
                .unwrap();
        let name = format!("cma_spend_registration_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let reader = RegistrationReader::new(&database, true);
        assert_eq!(reader.settings.name(), crate::store::settings::SETTINGS);
        assert_eq!(reader.budget.name(), super::super::COLLECTION);
        for collection in [&reader.settings, &reader.budget] {
            assert_eq!(
                collection.read_concern(),
                Some(&mongodb::options::ReadConcern::majority()),
            );
            assert_eq!(
                collection.write_concern(),
                Some(&mongodb::options::WriteConcern::majority()),
            );
        }
        let (original, ceilings) = RegistrationPolicy::admission_snapshot(&reader, 100)
            .await
            .unwrap();
        assert!(!original.configured);
        assert_eq!(original.operator_control, OperatorAdmissionState::Open);
        assert_eq!(ceilings, Ok(Default::default()));

        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        store.budget_settings.replace_one(
            doc! {"_id": "platform"},
            doc! {
                "_id": "platform",
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": 7_i64,
                "settings": mongodb::bson::serialize_to_bson(&layer2_core::PlatformSettings::default()).unwrap(),
                "admission_control": "invalid stored control",
                "admission_ceilings": "invalid stored ceilings",
            },
        ).upsert(true).await.unwrap();
        let (registration, ceilings) = RegistrationPolicy::admission_snapshot(&reader, 100)
            .await
            .unwrap();
        assert!(!registration.configured);
        assert!(registration.closures.is_empty());
        assert_eq!(
            registration.operator_control,
            OperatorAdmissionState::Unreadable
        );
        assert_eq!(ceilings, Err(()));
        assert_eq!(
            PlatformSpendLedger::admission_snapshot(&store, 100)
                .await
                .unwrap(),
            (registration.clone(), Err(()))
        );
        assert_eq!(
            PlatformSpendLedger::admission_state(&store, 100)
                .await
                .unwrap(),
            registration
        );
        database.drop().await.unwrap();
    }
}
