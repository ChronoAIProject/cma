//! Transactional operator ceilings and its activity evidence on one singleton.

use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::admission_history::HistoryTransactions;
use cma_usage::operator_ceilings_store::{
    decode_ceilings, CeilingsChangeRequest, CeilingsMongo, CeilingsRecords,
};
use layer2_core::admission::{
    AdmissionCeilingsRead, AdmissionCeilingsState, AdmissionCeilingsStore,
};
use layer2_core::{StoreError, SubjectId};
use mongodb::bson::Document;
#[cfg(test)]
use mongodb::bson::{doc, Bson};
use mongodb::{Client, ClientSession, Collection};

use super::activity::{ActivityDoc, ACTIVITY};
use super::durability::majority_collection;
use super::sandbox_mongo::{commit_transaction, start_transaction, TRANSACTION_ATTEMPTS};
use super::schema::{self, DOCUMENT_SCHEMA_VERSION};
use super::settings::SETTINGS;

#[path = "admission_ceilings/count_ports.rs"]
mod counts;
#[path = "admission_ceilings/history_ports.rs"]
mod history;
#[cfg(test)]
#[path = "admission_ceilings/mongo_tests.rs"]
mod mongo_tests;

pub struct MongoAdmissionCeilingsStore {
    initial_settings: super::settings_defaults::InitialSettings,
    client: Client,
    settings: Collection<Document>,
    activity: Collection<ActivityDoc>,
    database: mongodb::Database,
    deployment_limit: u16,
    pub(crate) pending_homes: super::pending_launch_homes::PendingLaunchHomes,
}

impl MongoAdmissionCeilingsStore {
    #[cfg(test)]
    pub(super) async fn open(
        client: &Client,
        database: &str,
        deployment_limit: u16,
    ) -> Result<Self, StoreError> {
        Self::open_with_defaults(client, database, deployment_limit, Default::default()).await
    }

    #[cfg(test)]
    pub(super) async fn open_with_defaults(
        client: &Client,
        database: &str,
        deployment_limit: u16,
        initial_settings: super::settings_defaults::InitialSettings,
    ) -> Result<Self, StoreError> {
        let database = client.database(database);
        super::sandbox_mongo::require_transaction_topology(&database).await?;
        Self::prepare_schema(&database).await?;
        schema::verify_existing_collections(&database, &[SETTINGS, ACTIVITY]).await?;
        Ok(Self::handles(&database, deployment_limit, initial_settings))
    }

    // formal: blocked — Prepare the existing settings and activity collections for operator_ceilings_write. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[SETTINGS, ACTIVITY]).await
    }

    // formal: blocked — Bind the existing majority MongoDB collections for operator_ceilings_write. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    pub(super) fn handles(
        database: &mongodb::Database,
        deployment_limit: u16,
        initial_settings: super::settings_defaults::InitialSettings,
    ) -> Self {
        Self {
            pending_homes: super::pending_launch_homes::PendingLaunchHomes::new(
                database.client(),
                database.name(),
            ),
            initial_settings,
            client: database.client().clone(),
            database: database.clone(),
            deployment_limit,
            settings: majority_collection(database, SETTINGS),
            activity: majority_collection(database, ACTIVITY),
        }
    }

    // formal: blocked — Pass the shared atomic observation to the retained pending-home driver. | pending_home_observation_survives_unset_retained_home_ceiling
    pub(super) fn with_activation(
        mut self,
        activation: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.pending_homes = self.pending_homes.with_activation(activation);
        self
    }

    // formal: blocked — Forward the pending-home repair switch to the existing MongoDB census. | pending_home_observation_survives_unset_retained_home_ceiling
    pub(crate) fn with_pending_home_reconciliation(mut self, enabled: bool) -> Self {
        self.pending_homes = self.pending_homes.with_enabled(enabled);
        self
    }

    // formal: blocked — Bind the actual MongoDB handles and application codecs to operator_ceilings_write. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    fn ceilings(&self) -> CeilingsMongo<'_, ApplicationCeilingsRecords, ActivityDoc> {
        CeilingsMongo {
            client: &self.client,
            settings: &self.settings,
            activity: &self.activity,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            history: history::change_document,
            activity_record: |change| {
                change
                    .activity_record()
                    .map(|record| ActivityDoc::from_record(&record))
            },
        }
    }
}

struct ApplicationCeilingsRecords;

impl CeilingsRecords for ApplicationCeilingsRecords {
    type State = AdmissionCeilingsState;
    type Change = layer2_core::admission::AdmissionCeilingsChange;

    // formal: blocked — Apply the canonical record validator after operator_ceilings_field decodes MongoDB BSON. | ceilings_are_strict_and_separate_from_predecessor_control
    fn validate(state: &Self::State) -> Result<(), StoreError> {
        state.validate()
    }

    // formal: blocked — Supply canonical policy change results to operator_ceilings_write on the guarded MongoDB session. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    fn changed(
        state: &Self::State,
        request: &CeilingsChangeRequest<'_>,
    ) -> Result<Option<Self::State>, StoreError> {
        state.changed(
            request.expected_revision,
            request.actor,
            request.reason,
            request.ceilings.clone(),
            request.now,
        )
    }

    // formal: no decision — Return the original record's revision.
    fn revision(state: &Self::State) -> u64 {
        state.revision
    }

    // formal: blocked — Borrow the canonical retained evidence supplied to operator_ceilings_evidence after the MongoDB write. | audit_or_history_write_failure_rolls_back_the_entire_change
    fn last_change(state: &Self::State) -> Option<&Self::Change> {
        state.last_change.as_ref()
    }
}

/// Parse the same settings document already read by every admission snapshot.
// formal: blocked — Use the original MongoDB schema and canonical validation around operator_ceilings_field. | ceilings_are_strict_and_separate_from_predecessor_control
pub(crate) fn from_document(document: &Document) -> Result<AdmissionCeilingsState, StoreError> {
    decode_ceilings::<ApplicationCeilingsRecords>(document, DOCUMENT_SCHEMA_VERSION)
}

#[async_trait::async_trait]
impl AdmissionCeilingsStore for MongoAdmissionCeilingsStore {
    // formal: blocked — Delegate the original pending-home correction to its fenced MongoDB driver. | pending_home_observation_survives_unset_retained_home_ceiling
    async fn reconcile_pending_homes(
        &self,
        observed: u64,
        actor: &SubjectId,
        reason: &str,
        dry_run: bool,
        now: u64,
    ) -> Result<layer2_core::admission::PendingHomesReconciliation, StoreError> {
        self.pending_homes
            .correct(observed, actor, reason, dry_run, now)
            .await
    }

    // formal: blocked — Read the original MongoDB singleton through operator_ceilings_field. | unreadable_policy_and_missing_history_are_never_repaired
    async fn read(&self) -> Result<AdmissionCeilingsState, StoreError> {
        self.ceilings().read().await
    }

    // formal: blocked — Read the original MongoDB history snapshot through admission_history_read. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    async fn read_with_history(&self) -> Result<AdmissionCeilingsRead, StoreError> {
        self.read_history_snapshot().await
    }

    // formal: blocked — Use the existing guarded MongoDB transaction and domain record through operator_ceilings_write. | ceilings_cas_history_audit_are_atomic_and_independent_of_control_and_settings
    async fn replace(
        &self,
        expected_revision: u64,
        actor: &SubjectId,
        reason: &str,
        ceilings: layer2_core::admission::AdmissionCeilings,
        now: u64,
    ) -> Result<AdmissionCeilingsState, StoreError> {
        self.ceilings()
            .replace(
                CeilingsChangeRequest {
                    expected_revision,
                    actor,
                    reason,
                    ceilings,
                    now,
                },
                HistoryTransactions {
                    attempts: TRANSACTION_ATTEMPTS,
                    start: |session| Box::pin(start_transaction(session)),
                    abort: |session| Box::pin(session.abort_guarded()),
                    commit: |session| Box::pin(commit_transaction(session)),
                },
                || {
                    mongodb::bson::serialize_to_bson(&self.initial_settings.platform())
                        .map_err(|_| StoreError::Malformed("serialize default settings".into()))
                },
            )
            .await
    }
}
