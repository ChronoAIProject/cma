//! Transaction-fenced public registration with the original CMA I/O ports.

use std::sync::atomic::{AtomicBool, Ordering};

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient, CommitResolution};
use cma_types::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession, Collection, Database,
};

use crate::registration_capacity_reads::{
    capacity_key, known_subject, read_activation, registration_count, registration_key,
    RegistrationActivationError,
};
use crate::registration_capacity_rules::{
    registration_availability_read, registration_available_count, registration_body_failure,
    registration_commit, registration_unactivated, registration_upper_bound,
    RegistrationAvailability, RegistrationBodyDisposition, RegistrationBodyFailure,
    RegistrationCommit, RegistrationCountError,
};
use crate::usage_store_rules::usage_replace_applied;

const ATTEMPTS: usize = 16;

#[async_trait::async_trait]
pub trait RegistrationCapacityPort: Sync {
    fn decode_limit(&self, document: Option<&Document>) -> Result<Option<u32>, ()>;
    fn now(&self) -> Option<i64>;
    async fn backoff(&self, attempt: usize);
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn abort(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn commit(&self, session: &mut ClientSession) -> CommitResolution<Error>;
    async fn lock_settings_limit(
        &self,
        settings: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<Option<u32>, RegistrationAttemptError>;
}

pub enum RegistrationAttemptError {
    Driver(Error),
    Unreadable,
}

pub struct RegistrationCapacityStore<'a, P> {
    pub database: &'a Database,
    pub admissions: &'a Collection<Document>,
    pub settings: &'a Collection<Document>,
    pub activation_required: bool,
    pub activated: &'a AtomicBool,
    pub schema_version: i64,
    pub port: P,
}

impl<P: RegistrationCapacityPort> RegistrationCapacityStore<'_, P> {
    // formal: core — Apply the retained receipt and evidence search to the actual MongoDB owner records. | registration_capacity_rules::registration_evidence_next
    pub async fn existing_subject(&self, subject: &SubjectId) -> Result<bool, StoreError> {
        known_subject(self.admissions, self.database, subject, None)
            .await
            .map_err(|error| StoreError::Unavailable(format!("read existing consumer: {error}")))
    }

    // The original unbounded, preactivation path avoids acquiring the cohort counter.
    // formal: core — Apply the exact unactivated admission and counter bound under the original settings snapshot. | registration_capacity_rules::registration_unactivated
    async fn apply(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, RegistrationAttemptError> {
        if known_subject(self.admissions, self.database, subject, Some(&mut *session))
            .await
            .map_err(RegistrationAttemptError::Driver)?
        {
            return Ok(true);
        }
        let limit = self
            .port
            .lock_settings_limit(self.settings, session)
            .await?;
        let active = read_activation(self.admissions, self.schema_version, Some(&mut *session))
            .await
            .map_err(|error| match error {
                RegistrationActivationError::Driver(error) => {
                    RegistrationAttemptError::Driver(error)
                }
                RegistrationActivationError::Unreadable(_) => RegistrationAttemptError::Unreadable,
            })?;
        if !active {
            // Keep the original short-circuit order of the sticky marker load.
            let observed = limit.is_none()
                && !self.activation_required
                && self.activated.load(Ordering::Relaxed);
            return Ok(registration_unactivated(
                limit,
                self.activation_required,
                observed,
            ));
        }
        self.activated.store(true, Ordering::Relaxed);
        let mut filter = capacity_key();
        filter.insert("document_schema_version", self.schema_version);
        filter.insert("activated_at", doc! {"$type":["int","long"],"$gte":0_i64});
        filter.insert(
            "count",
            doc! {"$type":["int","long"],"$gte":0_i64,"$lt":registration_upper_bound(limit)},
        );
        let reserved = self
            .admissions
            .update_one(filter, doc! {"$inc":{"count":1_i64}})
            .session(&mut *session)
            .await
            .map_err(RegistrationAttemptError::Driver)?;
        if !usage_replace_applied(reserved.matched_count) {
            return Ok(false);
        }
        let registered_at = self
            .port
            .now()
            .ok_or(RegistrationAttemptError::Unreadable)?;
        let mut receipt = registration_key(subject);
        receipt.insert("document_schema_version", self.schema_version);
        receipt.insert("registered_at", registered_at);
        self.admissions
            .insert_one(receipt)
            .session(session)
            .await
            .map_err(RegistrationAttemptError::Driver)?;
        Ok(true)
    }

    // The original start and terminal commands are provided by the application.
    // formal: core — Preserve unreadable, driver retry and terminal outcomes with the actual registration body result. | registration_capacity_rules::registration_body_failure
    pub async fn admit(&self, subject: &SubjectId) -> Result<bool, StoreError> {
        for attempt in 0..ATTEMPTS {
            self.port.backoff(attempt).await;
            let mut session = self
                .database
                .client()
                .start_session()
                .await
                .map_err(|error| {
                    StoreError::Unavailable(format!("start registration session: {error}"))
                })?;
            match self.port.start(&mut session).await {
                Ok(()) => {}
                Err(error) if is_transient(&error) => continue,
                Err(error) => {
                    return Err(StoreError::Unavailable(format!(
                        "start registration transaction: {error}"
                    )))
                }
            }
            match self.apply(subject, &mut session).await {
                Ok(accepted) => match registration_commit(self.port.commit(&mut session).await) {
                    RegistrationCommit::Return => return Ok(accepted),
                    RegistrationCommit::Retry => continue,
                    RegistrationCommit::Unknown(error) => {
                        return Err(StoreError::Unavailable(format!(
                            "registration commit outcome is unknown: {error}"
                        )))
                    }
                    RegistrationCommit::Failed(error) => {
                        return Err(StoreError::Unavailable(format!(
                            "commit registration: {error}"
                        )))
                    }
                },
                Err(failure) => {
                    let _ = self.port.abort(&mut session).await;
                    let failure = match failure {
                        RegistrationAttemptError::Unreadable => RegistrationBodyFailure::Unreadable,
                        RegistrationAttemptError::Driver(error) => {
                            RegistrationBodyFailure::Driver {
                                retry: is_transient(&error) || is_duplicate_key(&error),
                                error,
                            }
                        }
                    };
                    match registration_body_failure(failure) {
                        RegistrationBodyDisposition::Refuse => return Ok(false),
                        RegistrationBodyDisposition::Retry => continue,
                        RegistrationBodyDisposition::Driver(error) => {
                            return Err(StoreError::Unavailable(format!(
                                "reserve registration: {error}"
                            )))
                        }
                    }
                }
            }
        }
        tracing::warn!("registration contention exhausted the retry budget");
        Ok(false)
    }

    // formal: core — Use the original settings BSON snapshot before the proved availability read decision. | registration_capacity_rules::registration_availability_read
    pub async fn available(&self) -> Result<bool, StoreError> {
        let document = self
            .settings
            .find_one(doc! {"_id":"platform"})
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("read registration ceiling: {error}"))
            })?;
        self.available_with_limit(self.port.decode_limit(document.as_ref()))
            .await
    }

    // formal: core — Apply the proved read requirement and strict actual retained-count bound. | registration_capacity_rules::registration_available_count
    pub async fn available_with_limit(
        &self,
        limit: Result<Option<u32>, ()>,
    ) -> Result<bool, StoreError> {
        let upper = match registration_availability_read(limit, self.activation_required) {
            RegistrationAvailability::Refuse => return Ok(false),
            RegistrationAvailability::ReadCount { upper } => upper,
            RegistrationAvailability::CheckObservation { upper } => {
                if registration_unactivated(
                    limit.ok().flatten(),
                    self.activation_required,
                    self.activated.load(Ordering::Relaxed),
                ) {
                    return Ok(true);
                }
                upper
            }
        };
        let row = self
            .admissions
            .find_one(capacity_key())
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("read registration count: {error}"))
            })?;
        let Some(row) = row else { return Ok(false) };
        self.activated.store(true, Ordering::Relaxed);
        Ok(registration_available_count(
            registration_count(&row, self.schema_version)
                .map_err(|_| RegistrationCountError::Count),
            upper,
        ))
    }

    // formal: core — An unreadable ceiling refuses and a readable ceiling admits against the authoritative transaction. | registration_capacity_rules::registration_availability_read
    pub async fn admit_with_limit(
        &self,
        subject: &SubjectId,
        limit: Result<Option<u32>, ()>,
    ) -> Result<bool, StoreError> {
        if matches!(
            registration_availability_read(limit, self.activation_required),
            RegistrationAvailability::Refuse
        ) {
            return Ok(false);
        }
        self.admit(subject).await
    }
}
