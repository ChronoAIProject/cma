//! MongoDB persistence for deployment-wide platform settings.

use std::marker::PhantomData;

use cma_kit_mongo::{majority_collection, transactions::is_duplicate_key};
use mongodb::{bson::Document, Client, Collection, Database};
use tokio::sync::watch;

use crate::{
    activity::ActivityRecord,
    activity_storage::mongo::ActivityDoc,
    platform::{ConcurrencySettings, PlatformDefaults, PlatformSettings},
    platform_service::{PlatformSettingChanges, StoredPlatformSettings},
    profiles::draft_admission::{self, Error as AdmissionError, Mutation},
    rules::{settings_write_followup, SettingsWriteFollowup},
    settings_defaults::InitialSettings,
    StoreError,
};

use super::{
    concurrency::SettingsConcurrency,
    read::{read_revision, read_snapshot},
    write::prepare_settings_write,
    SettingsDoc,
};

pub const SETTINGS: &str = "platform_settings";

/// The active schema and guarded Profile-pin transaction used by settings writes.
#[async_trait::async_trait]
pub trait SettingsTransaction: Send + Sync {
    const SCHEMA_VERSION: i64;

    fn require_current(version: i64) -> Result<(), StoreError>;

    async fn transact(
        client: &Client,
        database: &Database,
        defaults: &PlatformDefaults,
        mutation: &Mutation,
    ) -> Result<Option<Document>, AdmissionError>;
}

/// Compare-and-set adapter for the singleton Platform settings document.
pub struct MongoSettingsStore<T> {
    initial_settings: InitialSettings,
    client: Client,
    settings: Collection<SettingsDoc>,
    concurrency: SettingsConcurrency,
    transaction: PhantomData<T>,
}

impl<T: SettingsTransaction> MongoSettingsStore<T> {
    // formal: no decision — Bind the supplied defaults and a majority collection.
    pub fn handles(database: &Database, initial_settings: InitialSettings) -> Self {
        Self {
            initial_settings,
            client: database.client().clone(),
            settings: majority_collection(database, SETTINGS),
            concurrency: SettingsConcurrency::default(),
            transaction: PhantomData,
        }
    }

    // formal: no decision — Subscribe to the current concurrency observation.
    pub fn concurrency(&self) -> watch::Receiver<(u64, ConcurrencySettings)> {
        self.concurrency.subscribe()
    }

    // formal: core — Publish the exact settings observation through the existing watch. | rules::observe_settings_concurrency
    fn observe(&self, stored: &StoredPlatformSettings) {
        self.concurrency.observe(stored);
    }

    // formal: blocked — MongoDB supplies the BSON settings singleton and the Tokio watch publishes its decoded settings. | rules::settings_readback_revision, rules::observe_settings_concurrency
    pub async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
        let stored =
            read_snapshot(&self.settings, self.initial_settings, T::require_current).await?;
        self.observe(&stored);
        Ok(stored)
    }

    // formal: blocked — The guarded transaction and MongoDB return the after-image or driver receipt. | rules::settings_write_revision, rules::settings_write_followup
    pub async fn replace_settings(
        &self,
        expected_revision: u64,
        settings: &PlatformSettings,
        changes: Option<&PlatformSettingChanges>,
        audit: Option<&ActivityRecord>,
    ) -> Result<StoredPlatformSettings, StoreError> {
        let write =
            prepare_settings_write(T::SCHEMA_VERSION, expected_revision, settings, changes)?;
        let database = self.client.database(&self.settings.namespace().db);
        let result = T::transact(
            &self.client,
            &database,
            &settings.defaults,
            &Mutation::Settings {
                collection: self.settings.clone_with_type::<Document>(),
                filter: write.filter,
                pipeline: write.pipeline,
                upsert: write.upsert,
                audit: audit.map(ActivityDoc::from_record).map(Box::new),
            },
        )
        .await;

        let evidence = result.map_err(|error| match error {
            AdmissionError::ReferenceUnavailable => None,
            AdmissionError::Driver(error) => {
                let conflict =
                    is_duplicate_key(&error) || draft_admission::is_transaction_conflict(&error);
                Some((conflict, error))
            }
        });
        match settings_write_followup(evidence) {
            SettingsWriteFollowup::Decode(document) => {
                let typed =
                    mongodb::bson::deserialize_from_document(document).map_err(|error| {
                        StoreError::Malformed(format!("platform settings: {error}"))
                    })?;
                let stored = super::from_doc(typed, T::require_current)?;
                self.observe(&stored);
                Ok(stored)
            }
            SettingsWriteFollowup::ReadConflict => Err(StoreError::RevisionConflict {
                expected: expected_revision,
                actual: read_revision(&self.settings, T::require_current).await?,
            }),
            SettingsWriteFollowup::ReferenceUnavailable => Err(StoreError::ReferenceUnavailable(
                "platform defaults reference an unavailable Profile".into(),
            )),
            SettingsWriteFollowup::Unavailable(error) => Err(StoreError::Unavailable(format!(
                "replace platform settings: {error}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{ActivityAction, ActivityOutcome};
    use mongodb::bson::doc;

    struct RecordingWrite;

    #[async_trait::async_trait]
    impl SettingsTransaction for RecordingWrite {
        const SCHEMA_VERSION: i64 = 5;

        fn require_current(version: i64) -> Result<(), StoreError> {
            assert_eq!(version, Self::SCHEMA_VERSION);
            Ok(())
        }

        async fn transact(
            _client: &Client,
            database: &Database,
            defaults: &PlatformDefaults,
            mutation: &Mutation,
        ) -> Result<Option<Document>, AdmissionError> {
            let Mutation::Settings {
                collection,
                filter,
                pipeline,
                upsert,
                audit,
            } = mutation
            else {
                panic!("settings replacement must write the singleton")
            };
            assert_eq!(database.name(), "settings_fixture");
            assert_eq!(collection.name(), "platform_settings");
            assert_eq!(defaults, &PlatformSettings::default().defaults);
            assert_eq!(
                filter,
                &doc! {"_id":"platform","document_schema_version":5_i64,"revision":0_i64}
            );
            assert!(*upsert);
            assert_eq!(pipeline.len(), 1);
            let entry = mongodb::bson::serialize_to_document(audit.as_ref().unwrap()).unwrap();
            assert_eq!(
                entry
                    .get_document("record")
                    .unwrap()
                    .get_str("action")
                    .unwrap(),
                "configure"
            );
            let settings = PlatformSettings::default();
            Ok(Some(
                mongodb::bson::serialize_to_document(&SettingsDoc {
                    id: "platform".into(),
                    document_schema_version: Self::SCHEMA_VERSION,
                    settings,
                    concurrency: ConcurrencySettings {
                        ordinary_relay_requests: Some(3),
                        ..Default::default()
                    },
                    agent_open_concurrency: None,
                    revision: 1,
                    setting_changes: None,
                })
                .unwrap(),
            ))
        }
    }

    #[tokio::test]
    async fn settings_mongo_replacement_sends_default_pins_and_audit_then_publishes_the_returned_row(
    ) {
        let client = Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
        let store = MongoSettingsStore::<RecordingWrite>::handles(
            &client.database("settings_fixture"),
            Default::default(),
        );
        let mut concurrency = store.concurrency();
        let audit = ActivityRecord::new(ActivityAction::Configure, ActivityOutcome::Succeeded);
        let stored = store
            .replace_settings(
                0,
                &PlatformSettings::default(),
                Some(&Default::default()),
                Some(&audit),
            )
            .await
            .unwrap();
        assert_eq!(stored.revision, 1);
        assert_eq!(
            concurrency.borrow_and_update().1.ordinary_relay_requests,
            Some(3)
        );
    }
    #[tokio::test]
    async fn unrelated_settings_revisions_advance_without_waking_admission() {
        let client = Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
        let store = MongoSettingsStore::<RecordingWrite>::handles(
            &client.database("settings_test"),
            Default::default(),
        );
        let mut receiver = store.concurrency();
        assert_eq!(*receiver.borrow(), (0, ConcurrencySettings::default()));
        let mut current = StoredPlatformSettings {
            settings: PlatformSettings::default(),
            revision: 1,
            changes: Default::default(),
        };
        current.settings.concurrency.ordinary_relay_requests = Some(1);
        store.observe(&current);
        receiver.borrow_and_update();
        current.revision = 2;
        store.observe(&current);
        assert!(
            !receiver.has_changed().unwrap(),
            "an unrelated settings write must not restart preview admission"
        );
        assert_eq!(receiver.borrow().0, 2);
        current.revision = 1;
        current.settings.concurrency.ordinary_relay_requests = Some(2);
        store.observe(&current);
        assert_eq!(receiver.borrow().1.ordinary_relay_requests, Some(1));
        current.revision = 3;
        current.settings.concurrency.agent_open_concurrency = Some(12);
        store.observe(&current);
        assert!(receiver.has_changed().unwrap());
        assert_eq!(
            receiver.borrow_and_update().1.agent_open_concurrency,
            Some(12)
        );
        current.settings.concurrency.agent_open_concurrency = Some(8);
        store.observe(&current);
        assert!(!receiver.has_changed().unwrap());
        assert_eq!(receiver.borrow().1.agent_open_concurrency, Some(12));
        current.revision = 2;
        current.settings.concurrency.agent_open_concurrency = Some(3);
        store.observe(&current);
        assert!(!receiver.has_changed().unwrap());
        assert_eq!(receiver.borrow().1.agent_open_concurrency, Some(12));
    }
}
