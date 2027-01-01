//! Guarded operator ceilings and their immutable evidence on the same session.

use cma_kit_mongo::{
    require_version,
    retry::contention_backoff,
    transactions::{is_duplicate_key, is_transient},
};
use cma_types::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    Client, ClientSession, Collection,
};
use serde::{de::DeserializeOwned, Serialize};

use crate::admission::AdmissionCeilings;
use crate::admission_history::HistoryTransactions;
use crate::admission_history_rules::{
    admission_history_start, HistoryStartPlan, HistoryStartResult,
};
use crate::allocated_project_rules::projection_body_retry;
use crate::operator_ceilings_rules::{
    operator_ceilings_evidence, operator_ceilings_failure, operator_ceilings_field,
    operator_ceilings_write, CeilingsFailure, CeilingsFailureAction, CeilingsFence, CeilingsField,
    CeilingsWrite,
};
use crate::registration_capacity_rules::{registration_commit, RegistrationCommit};
use crate::usage_store_rules::usage_replace_applied;

pub struct CeilingsChangeRequest<'a> {
    pub expected_revision: u64,
    pub actor: &'a SubjectId,
    pub reason: &'a str,
    pub ceilings: AdmissionCeilings,
    pub now: u64,
}

pub trait CeilingsRecords {
    type State: Default + DeserializeOwned + Serialize + Send + Sync;
    type Change: Sync;

    fn validate(state: &Self::State) -> Result<(), StoreError>;
    fn changed(
        state: &Self::State,
        request: &CeilingsChangeRequest<'_>,
    ) -> Result<Option<Self::State>, StoreError>;
    fn revision(state: &Self::State) -> u64;
    fn last_change(state: &Self::State) -> Option<&Self::Change>;
}

pub struct CeilingsMongo<'a, Records: CeilingsRecords, Activity: Send + Sync> {
    pub client: &'a Client,
    pub settings: &'a Collection<Document>,
    pub activity: &'a Collection<Activity>,
    pub schema_version: i64,
    pub history: fn(&Records::Change) -> Result<Document, StoreError>,
    pub activity_record: fn(&Records::Change) -> Result<Activity, StoreError>,
}

enum ApplyError {
    Driver(mongodb::error::Error),
    Domain(StoreError),
}

// formal: core — Read the original schema and apply the proved field disposition before validating the decoded record. | operator_ceilings_rules::operator_ceilings_field
pub fn decode_ceilings<Records: CeilingsRecords>(
    document: &Document,
    schema_version: i64,
) -> Result<Records::State, StoreError> {
    require_version(document, schema_version).map_err(StoreError::Malformed)?;
    let field = document
        .get("admission_ceilings")
        .map(|value| value.as_document().ok_or(()));
    let state: Records::State = match operator_ceilings_field(field) {
        CeilingsField::Default => Records::State::default(),
        CeilingsField::Decode(document) => {
            mongodb::bson::deserialize_from_document(document.clone())
                .map_err(|_| StoreError::Malformed("stored admission ceilings is invalid".into()))?
        }
        CeilingsField::Malformed => {
            return Err(StoreError::Malformed(
                "stored admission ceilings is not a document".into(),
            ))
        }
    };
    Records::validate(&state)?;
    Ok(state)
}

impl<Records, Activity> CeilingsMongo<'_, Records, Activity>
where
    Records: CeilingsRecords,
    Activity: Serialize + Send + Sync,
{
    // formal: core — Read the actual MongoDB singleton and apply the field decoder to its saved record. | operator_ceilings_rules::operator_ceilings_field
    pub async fn read(&self) -> Result<Records::State, StoreError> {
        self.settings
            .find_one(doc! {"_id": "platform"})
            .await
            .map_err(|error| StoreError::Unavailable(format!("read admission ceilings: {error}")))?
            .as_ref()
            .map(|document| decode_ceilings::<Records>(document, self.schema_version))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    // formal: core — Apply the actual domain change, saved revision, and document presence to the proved write selection. | operator_ceilings_rules::operator_ceilings_write
    async fn apply(
        &self,
        request: &CeilingsChangeRequest<'_>,
        session: &mut ClientSession,
        default_settings: &(impl Fn() -> Result<Bson, StoreError> + Sync),
    ) -> Result<Records::State, ApplyError> {
        let document = self
            .settings
            .find_one(doc! {"_id": "platform"})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let current = document
            .as_ref()
            .map(|document| decode_ceilings::<Records>(document, self.schema_version))
            .transpose()
            .map_err(ApplyError::Domain)?
            .unwrap_or_default();
        let change = Records::changed(&current, request).map_err(ApplyError::Domain)?;
        let (next, fence) = match operator_ceilings_write(
            change,
            document.is_some(),
            Records::revision(&current),
        ) {
            CeilingsWrite::Unchanged => return Ok(current),
            CeilingsWrite::Update { next, fence } => (next, fence),
        };
        let control = mongodb::bson::serialize_to_bson(&next).map_err(|_| {
            ApplyError::Domain(StoreError::Malformed("serialize admission ceilings".into()))
        })?;
        match fence {
            CeilingsFence::Insert => {
                let settings = default_settings().map_err(ApplyError::Domain)?;
                self.settings
                    .insert_one(doc! {
                        "_id": "platform", "document_schema_version": self.schema_version,
                        "revision": 0_i64, "settings": settings, "admission_ceilings": control,
                    })
                    .session(&mut *session)
                    .await
                    .map_err(ApplyError::Driver)?;
            }
            CeilingsFence::SetInitial => {
                let filter = doc! {
                    "_id": "platform", "document_schema_version": self.schema_version,
                    "$or": [
                        {"admission_ceilings": {"$exists": false}},
                        {"admission_ceilings.revision": 0_i64},
                    ],
                };
                self.update(filter, control, session).await?;
            }
            CeilingsFence::SetRevision(revision) => {
                let filter = doc! {
                    "_id": "platform", "document_schema_version": self.schema_version,
                    "admission_ceilings.revision": revision as i64,
                };
                self.update(filter, control, session).await?;
            }
        }
        let evidence = operator_ceilings_evidence(Records::last_change(&next)).map_err(|()| {
            ApplyError::Domain(StoreError::Unavailable(
                "admission change evidence missing".into(),
            ))
        })?;
        self.settings
            .insert_one((self.history)(evidence).map_err(ApplyError::Domain)?)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        self.activity
            .insert_one((self.activity_record)(evidence).map_err(ApplyError::Domain)?)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(next)
    }

    // formal: core — Require one actual MongoDB match for an admission ceilings compare-and-set. | usage_store_rules::usage_replace_applied
    async fn update(
        &self,
        filter: Document,
        control: Bson,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let saved = self
            .settings
            .update_one(filter, doc! {"$set": {"admission_ceilings": control}})
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if !usage_replace_applied(saved.matched_count) {
            return Err(ApplyError::Domain(StoreError::Unavailable(
                "admission ceilings CAS did not match".into(),
            )));
        }
        Ok(())
    }

    // formal: core — Use the proved failure disposition after abort on the actual guarded MongoDB session. | operator_ceilings_rules::operator_ceilings_failure
    pub async fn replace(
        &self,
        request: CeilingsChangeRequest<'_>,
        transactions: HistoryTransactions,
        default_settings: impl Fn() -> Result<Bson, StoreError> + Send + Sync,
    ) -> Result<Records::State, StoreError> {
        for attempt in 0..transactions.attempts {
            contention_backoff(attempt).await;
            let mut session = self.client.start_session().await.map_err(|error| {
                StoreError::Unavailable(format!("start admission session: {error}"))
            })?;
            let start = match (transactions.start)(&mut session).await {
                Ok(()) => HistoryStartResult::Started,
                Err(error) if is_transient(&error) => HistoryStartResult::Transient,
                Err(error) => HistoryStartResult::Failed(error),
            };
            match admission_history_start(start) {
                HistoryStartPlan::Read => {}
                HistoryStartPlan::Retry => continue,
                HistoryStartPlan::Refuse(error) => {
                    return Err(StoreError::Unavailable(format!(
                        "start admission transaction: {error}"
                    )));
                }
            }
            match self.apply(&request, &mut session, &default_settings).await {
                Ok(next) => match registration_commit((transactions.commit)(&mut session).await) {
                    RegistrationCommit::Return => return Ok(next),
                    RegistrationCommit::Retry => continue,
                    RegistrationCommit::Unknown(error) => {
                        return Err(StoreError::Unavailable(format!(
                            "admission commit outcome is unknown: {error}"
                        )));
                    }
                    RegistrationCommit::Failed(error) => {
                        return Err(StoreError::Unavailable(format!(
                            "commit admission change: {error}"
                        )));
                    }
                },
                Err(failure) => {
                    let _ = (transactions.abort)(&mut session).await;
                    let failure = match failure {
                        ApplyError::Driver(error) => CeilingsFailure::Driver {
                            retry: projection_body_retry(
                                is_transient(&error),
                                is_duplicate_key(&error),
                            ),
                            error,
                        },
                        ApplyError::Domain(error) => CeilingsFailure::Domain(error),
                    };
                    match operator_ceilings_failure(failure) {
                        CeilingsFailureAction::Retry => continue,
                        CeilingsFailureAction::Domain(error) => return Err(error),
                        CeilingsFailureAction::Driver(error) => {
                            return Err(StoreError::Unavailable(format!(
                                "write admission change: {error}"
                            )));
                        }
                    }
                }
            }
        }
        Err(StoreError::Unavailable(
            "admission transaction contention exhausted the retry budget".into(),
        ))
    }
}
