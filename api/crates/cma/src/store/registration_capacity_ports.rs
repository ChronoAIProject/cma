//! Bind Usage registration capacity to the original CMA settings and transactions.

use std::sync::atomic::AtomicBool;

use cma_usage::registration_capacity_reads::{self, capacity_key};
use cma_usage::registration_capacity_rules::{
    registration_open, RegistrationMarker, RegistrationOpen,
};
use cma_usage::registration_capacity_store::{
    RegistrationAttemptError, RegistrationCapacityPort, RegistrationCapacityStore,
};
use layer2_core::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection, Database,
};

use super::sandbox_mongo::{
    commit_transaction, require_transaction_topology, start_transaction, CommitOutcome,
};
use super::settings_defaults::InitialSettings;
use super::{
    durability::majority_collection,
    schema::{self, DOCUMENT_SCHEMA_VERSION},
};
use crate::auth::registration::RegistrationCapacity;
use crate::store::transaction_terminal::GuardedTerminal as _;

const ADMISSIONS: &str = "sandbox_admissions";
const SETTINGS: &str = "platform_settings";

#[cfg(test)]
use cma_usage::registration_capacity_reads::EXISTING_EVIDENCE;
#[cfg(test)]
use mongodb::bson::Bson;
#[cfg(test)]
use std::sync::atomic::Ordering;
#[cfg(test)]
#[path = "registration_capacity/mongo_tests.rs"]
mod mongo_tests;

pub struct MongoRegistrationCapacityStore {
    initial_settings: super::settings_defaults::InitialSettings,
    client: Client,
    database: Database,
    admissions: Collection<Document>,
    settings: Collection<Document>,
    activated: std::sync::Arc<AtomicBool>,
    activation_required: bool,
}

impl MongoRegistrationCapacityStore {
    // formal: blocked — Clone the original atomic observation used by registration_unactivated. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(crate) fn activation_observation(&self) -> std::sync::Arc<AtomicBool> {
        self.activated.clone()
    }

    #[cfg(test)]
    pub(crate) async fn open(
        client: &Client,
        database: &str,
        writes_enabled: bool,
    ) -> Result<Self, StoreError> {
        Self::open_with_defaults(client, database, writes_enabled, Default::default()).await
    }

    /// Activation establishes the cohort boundary once and survives gate closure.
    #[cfg(test)]
    pub(crate) async fn open_with_defaults(
        client: &Client,
        database: &str,
        writes_enabled: bool,
        initial_settings: super::settings_defaults::InitialSettings,
    ) -> Result<Self, StoreError> {
        let database = client.database(database);
        Self::prepare_schema(&database).await?;
        if writes_enabled {
            match Self::prepare_activation(&database, initial_settings).await {
                Ok(()) | Err(StoreError::Malformed(_)) => (),
                Err(error) => return Err(error),
            }
        }
        Self::open_existing(&database, writes_enabled, initial_settings).await
    }

    // formal: blocked — Prepare the original MongoDB collections required for registration_open. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[ADMISSIONS, SETTINGS]).await
    }

    // formal: blocked — Read the actual MongoDB marker before registration_retained_count accepts activation. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(in crate::store) async fn activation_prepared(db: &Database) -> Result<bool, StoreError> {
        activation::read(&majority_collection(db, ADMISSIONS), None)
            .await
            .map_err(activation::Error::into_store_error)
    }

    // formal: blocked — Check the MongoDB topology and invoke the original marker insertion when registration_activation_retry calls for it. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(in crate::store) async fn prepare_activation(
        db: &Database,
        initial: super::settings_defaults::InitialSettings,
    ) -> Result<(), StoreError> {
        require_transaction_topology(db).await?;
        activation::activate(
            db.client(),
            &majority_collection(db, ADMISSIONS),
            &majority_collection(db, SETTINGS),
            initial,
        )
        .await
    }

    // Serving startup boundary: apply registration_open to the exact marker and preserve quarantine.
    // formal: blocked — Read the actual MongoDB marker and apply registration_open before setting the sticky observation. | registration_quarantine_keeps_existing_subject_and_preserves_bad_marker
    pub(super) async fn open_existing(
        database: &Database,
        writes_enabled: bool,
        initial_settings: super::settings_defaults::InitialSettings,
    ) -> Result<Self, StoreError> {
        require_transaction_topology(database).await?;
        let client = database.client();
        let admissions: Collection<Document> = majority_collection(database, ADMISSIONS);
        let settings = majority_collection(database, SETTINGS);
        let marker = admissions.find_one(capacity_key()).await.map_err(|error| {
            StoreError::Unavailable(format!("read registration activation: {error}"))
        })?;
        let marker = match marker.as_ref() {
            None => RegistrationMarker::Missing,
            Some(row) if registration_count(row).is_err() => RegistrationMarker::Unreadable,
            Some(_) => RegistrationMarker::Readable,
        };
        let (activated, quarantine) = match registration_open(writes_enabled, marker) {
            RegistrationOpen::MissingActivation => {
                return Err(StoreError::Unavailable(
                    "registration capacity activation is missing".into(),
                ));
            }
            RegistrationOpen::Open {
                activated,
                quarantine,
            } => (activated, quarantine),
        };
        if quarantine {
            tracing::error!(
                collection = ADMISSIONS,
                record = "registration_capacity",
                "Registration authority quarantined"
            );
        }
        Ok(Self {
            initial_settings,
            client: client.clone(),
            settings,
            database: database.clone(),
            admissions,
            activated: std::sync::Arc::new(AtomicBool::new(activated)),
            activation_required: writes_enabled,
        })
    }

    // formal: blocked — Bind the original MongoDB collection and atomic observation used by registration_unactivated. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    fn registration_capacity(&self) -> RegistrationCapacityStore<'_, RegistrationPort> {
        RegistrationCapacityStore {
            database: &self.database,
            admissions: &self.admissions,
            settings: &self.settings,
            activation_required: self.activation_required,
            activated: &self.activated,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            port: RegistrationPort {
                initial: self.initial_settings,
            },
        }
    }
}

// formal: blocked — Validate the actual MongoDB schema and counter through registration_retained_count. | registration_quarantine_keeps_existing_subject_and_preserves_bad_marker
pub(crate) fn registration_count(document: &Document) -> Result<u64, StoreError> {
    registration_capacity_reads::registration_count(document, DOCUMENT_SCHEMA_VERSION)
}

#[cfg(test)]
fn read_count(document: &Document) -> Result<u64, StoreError> {
    registration_count(document)
}

pub(crate) use registration_capacity_reads::is_public;

#[async_trait::async_trait]
impl RegistrationCapacity for MongoRegistrationCapacityStore {
    // formal: blocked — Delegate MongoDB evidence lookup to registration_evidence_next. | retained_sign_in_directory_and_owned_resources_are_never_public
    async fn existing_subject(&self, subject: &SubjectId) -> Result<bool, StoreError> {
        self.registration_capacity().existing_subject(subject).await
    }

    // formal: blocked — Delegate the original MongoDB transaction to the production registration_commit admission. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    async fn admit(&self, subject: &SubjectId) -> Result<bool, StoreError> {
        self.registration_capacity().admit(subject).await
    }

    // formal: blocked — Delegate the original MongoDB settings and marker reads to registration_availability_read. | unset_registration_advisory_adds_no_capacity_query
    async fn available(&self) -> Result<bool, StoreError> {
        self.registration_capacity().available().await
    }

    // formal: blocked — Supply the passed ceiling to registration_availability_read on the original MongoDB marker. | unset_registration_advisory_adds_no_capacity_query
    async fn available_with_limit(
        &self,
        limit: Result<Option<u32>, ()>,
    ) -> Result<bool, StoreError> {
        self.registration_capacity()
            .available_with_limit(limit)
            .await
    }

    // formal: blocked — Supply the passed ceiling before registration_availability_read admits the MongoDB transaction. | unreadable_ceilings_refuse_fresh_registration_but_keep_existing_subjects
    async fn admit_with_limit(
        &self,
        subject: &SubjectId,
        limit: Result<Option<u32>, ()>,
    ) -> Result<bool, StoreError> {
        self.registration_capacity()
            .admit_with_limit(subject, limit)
            .await
    }
}

struct RegistrationPort {
    initial: InitialSettings,
}

#[async_trait::async_trait]
impl RegistrationCapacityPort for RegistrationPort {
    // formal: blocked — Use the original MongoDB settings and admission ceilings decoders for registration_availability_read. | unreadable_ceilings_refuse_fresh_registration_but_keep_existing_subjects
    fn decode_limit(&self, document: Option<&Document>) -> Result<Option<u32>, ()> {
        if let Some(document) = document {
            super::settings::read_settings(document.clone()).map_err(|_| ())?;
        }
        document
            .map(super::admission_ceilings::from_document)
            .transpose()
            .map(|state| state.unwrap_or_default().ceilings.registrations)
            .map_err(|_| ())
    }

    // formal: blocked — Read the original wall clock for the receipt written after registration_evidence_next. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    fn now(&self) -> Option<i64> {
        layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339())
            .and_then(|now| i64::try_from(now).ok())
    }

    // formal: blocked — Use the original async backoff before the transaction selected by registration_commit. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    async fn backoff(&self, attempt: usize) {
        super::contention::backoff(attempt).await;
    }

    // formal: blocked — Start the original guarded MongoDB session used by registration_commit. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    async fn start(&self, session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
        start_transaction(session).await
    }

    // formal: blocked — Abort the original guarded MongoDB session before registration_body_failure. | registration_quarantine_keeps_existing_subject_and_preserves_bad_marker
    async fn abort(&self, session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
        session.abort_guarded().await
    }

    // formal: blocked — Supply the original MongoDB commit outcome to registration_commit. | concurrent_registration_boundary_admits_exactly_the_available_capacity
    async fn commit(&self, session: &mut ClientSession) -> CommitOutcome {
        commit_transaction(session).await
    }

    // formal: blocked — Read and lock the original MongoDB settings before registration_unactivated. | unreadable_ceilings_refuse_fresh_registration_but_keep_existing_subjects
    async fn lock_settings_limit(
        &self,
        settings: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<Option<u32>, RegistrationAttemptError> {
        let locked = super::settings_barrier::acquire(settings, self.initial, session)
            .await
            .map_err(|error| match error {
                super::settings_barrier::Error::Driver(error) => {
                    RegistrationAttemptError::Driver(error)
                }
                super::settings_barrier::Error::Unreadable => RegistrationAttemptError::Unreadable,
            })?;
        let state = super::admission_ceilings::from_document(locked.document())
            .map_err(|_| RegistrationAttemptError::Unreadable)?;
        Ok(state.ceilings.registrations)
    }
}

pub(crate) mod activation {
    use super::*;
    use cma_usage::registration_activation::{
        activation_store_error, RegistrationActivation, RegistrationActivationPort,
    };
    use cma_usage::registration_capacity_reads::{read_activation, RegistrationActivationError};
    use cma_usage::registration_capacity_rules::{registration_commit, RegistrationCommit};

    pub(crate) enum Error {
        Driver(mongodb::error::Error),
        Unreadable(StoreError),
    }

    impl Error {
        // formal: blocked — Keep the actual MongoDB activation error and decoded marker failure from registration_retained_count. | registration_quarantine_keeps_existing_subject_and_preserves_bad_marker
        pub(in crate::store) fn into_store_error(self) -> StoreError {
            activation_store_error(match self {
                Self::Driver(error) => RegistrationActivationError::Driver(error),
                Self::Unreadable(error) => RegistrationActivationError::Unreadable(error),
            })
        }
    }

    // formal: blocked — Project the original MongoDB activation marker for registration_retained_count. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(crate) async fn read(
        admissions: &Collection<Document>,
        session: Option<&mut ClientSession>,
    ) -> Result<bool, Error> {
        read_activation(admissions, DOCUMENT_SCHEMA_VERSION, session)
            .await
            .map_err(|error| match error {
                RegistrationActivationError::Driver(error) => Error::Driver(error),
                RegistrationActivationError::Unreadable(error) => Error::Unreadable(error),
            })
    }

    // formal: blocked — Use the same MongoDB session and settings gate before applying registration_activation_retry. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
    pub(super) async fn activate(
        client: &Client,
        admissions: &Collection<Document>,
        settings: &Collection<Document>,
        initial: InitialSettings,
    ) -> Result<(), StoreError> {
        RegistrationActivation {
            client,
            admissions,
            settings,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            port: &RegistrationPort { initial },
        }
        .activate()
        .await
    }

    #[async_trait::async_trait]
    impl RegistrationActivationPort for RegistrationPort {
        // formal: blocked — Read the original wall clock for the receipt written after registration_evidence_next. | concurrent_registration_boundary_admits_exactly_the_available_capacity
        fn now(&self) -> Option<i64> {
            RegistrationCapacityPort::now(self)
        }

        // formal: blocked — Use the original async backoff before the transaction selected by registration_commit. | concurrent_registration_boundary_admits_exactly_the_available_capacity
        async fn backoff(&self, attempt: usize) {
            RegistrationCapacityPort::backoff(self, attempt).await;
        }

        // formal: blocked — Start the original guarded MongoDB session used by registration_commit. | concurrent_registration_boundary_admits_exactly_the_available_capacity
        async fn start(&self, session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
            RegistrationCapacityPort::start(self, session).await
        }

        // formal: blocked — Abort the original guarded MongoDB session before registration_body_failure. | registration_quarantine_keeps_existing_subject_and_preserves_bad_marker
        async fn abort(&self, session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
            RegistrationCapacityPort::abort(self, session).await
        }

        // formal: blocked — Acquire the original MongoDB settings fence before registration_retained_count. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
        async fn lock_settings(
            &self,
            settings: &Collection<Document>,
            session: &mut ClientSession,
        ) -> Result<(), RegistrationActivationError> {
            crate::store::settings_barrier::acquire(settings, self.initial, session)
                .await
                .map(|_| ())
                .map_err(|error| match error {
                    crate::store::settings_barrier::Error::Driver(error) => {
                        RegistrationActivationError::Driver(error)
                    }
                    crate::store::settings_barrier::Error::Unreadable => {
                        RegistrationActivationError::Unreadable(StoreError::Malformed(
                            "activation settings are unreadable".into(),
                        ))
                    }
                })
        }

        // formal: blocked — Keep the actual MongoDB commit and migration receipt through registration_commit. | never_opened_gate_writes_no_cohort_records_and_activation_survives_closure
        async fn commit_activation(
            &self,
            client: &Client,
            admissions: &Collection<Document>,
            session: &mut ClientSession,
        ) -> Result<bool, mongodb::error::Error> {
            let database = client.database(&admissions.namespace().db);
            cma_service_migrations::effect(
                &database,
                doc! {"prepareRegistrationCapacity":{"collection":admissions.name(),"id":capacity_key()}},
                async {
                    match registration_commit(commit_transaction(session).await) {
                        RegistrationCommit::Return => Ok(true),
                        RegistrationCommit::Retry => Ok(false),
                        RegistrationCommit::Unknown(error) => Err(mongodb::error::Error::custom(
                            format!("activation commit outcome is unknown: {error}"),
                        )),
                        RegistrationCommit::Failed(error) => Err(error),
                    }
                },
            ).await
        }
    }
}
