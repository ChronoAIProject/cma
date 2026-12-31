//! Supply the original settings codec and guarded MongoDB effects to Usage.

use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::budget_spend_ledger::{
    self as usage, BudgetSpendSettings, CloudObservationAttempt, CloudObservationPorts,
    CloudObservationStore, CloudObservationTransaction,
};
use cma_usage::budget_spend_ledger_rules::{budget_spend_settings_fields, cloud_observation_input};
use cma_usage::budget_transition_rules::{budget_transition_aborted_error, BudgetTransitionCommit};
use layer2_core::budget::{
    BudgetError, CloudObservationInput, Evaluation, ObservationError, PlatformAdmissionState,
    PlatformBudgetPolicy, PlatformSpendLedger, PlatformSpendState,
};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection, Database};

use super::period::{ensure_period_row, load_or_open, read_snapshot, save_period, snapshot};
use super::{decode, ApplyError, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

#[path = "evaluation_ports.rs"]
mod evaluation;

impl MongoSandboxStore {
    // formal: core — Read the original period with the configured MongoDB counter layout. | cma_usage::budget_period_storage_rules::budget_period_root_identity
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

    // formal: core — Supply the current platform snapshot and the original plain read and fenced evaluation. | cma_usage::budget_spend_ledger_rules::budget_spend_policy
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

// formal: core — Project the selected policy, revision, control and ceilings from the existing BSON settings decoder. | cma_usage::budget_spend_ledger_rules::budget_spend_settings_fields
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
    // formal: core — Construct both collections with the original majority options. | cma_kit_mongo::durability::rules::majority_collection_options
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
    // formal: core — Async trait adapter supplies the original majority settings and period collections. | cma_usage::budget_spend_ledger_rules::budget_spend_admission_state
    async fn admission_snapshot(
        &self,
        now: u64,
    ) -> Result<crate::auth::registration::RegistrationAdmission, BudgetError> {
        read_admission_snapshot(&self.settings, &self.budget, self.counter_shards, now).await
    }
}

// formal: core — Supply the actual settings read and configured period read to Usage registration admission. | cma_usage::budget_spend_ledger_rules::budget_spend_admission_state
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
    // formal: core — Project the state from the original admission read at the async trait boundary. | cma_usage::budget_spend_ledger_rules::budget_spend_admission_state
    async fn admission_state(&self, now: u64) -> Result<PlatformAdmissionState, BudgetError> {
        self.admission_snapshot(now).await.map(|(state, _)| state)
    }

    // formal: core — Read the same platform and admission collections at the async trait boundary. | cma_usage::budget_spend_ledger_rules::budget_spend_admission_state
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

    // formal: core — Supply the real settings and configured ledger read to the Usage read model. | cma_usage::budget_spend_ledger_rules::budget_spend_read_state
    async fn spend_state(&self, now: u64) -> Result<PlatformSpendState, BudgetError> {
        usage::read_spend_state(
            usage::read_spend_settings(&self.budget_settings, decode_spend_settings).await?,
            now,
            |start| self.period_ledger(start),
        )
        .await
    }

    // formal: core — Admit the exact input before taking the platform lock and keep the response read after its release. | cma_usage::budget_spend_ledger_rules::cloud_observation_input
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
                    commit: async |session: &mut ClientSession| match commit_transaction(session)
                        .await
                    {
                        CommitOutcome::Committed => BudgetTransitionCommit::Committed,
                        CommitOutcome::Retry(_) => BudgetTransitionCommit::Retry,
                        CommitOutcome::Unknown(_) => BudgetTransitionCommit::Unknown,
                        CommitOutcome::Failed(_) => BudgetTransitionCommit::Failed,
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

// formal: core — Keep the existing same-session observation codec, period load, counter fence and save. | cma_usage::budget_spend_ledger_rules::cloud_observation_write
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

// formal: core — Classify the actual MongoDB error through the existing transient and duplicate predicates. | cma_usage::budget_transition_rules::budget_transition_aborted_error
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
