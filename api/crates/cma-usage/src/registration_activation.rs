//! First activation uses the original settings lock and migration-effect commit.

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use cma_types::StoreError;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    Client, ClientSession, Collection,
};

use crate::registration_capacity_reads::{
    capacity_key, read_activation, RegistrationActivationError,
};
use crate::registration_capacity_rules::registration_activation_retry;

const ATTEMPTS: usize = 16;

#[async_trait::async_trait]
pub trait RegistrationActivationPort: Sync {
    fn now(&self) -> Option<i64>;
    async fn backoff(&self, attempt: usize);
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn abort(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn lock_settings(
        &self,
        settings: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<(), RegistrationActivationError>;
    async fn commit_activation(
        &self,
        client: &Client,
        admissions: &Collection<Document>,
        session: &mut ClientSession,
    ) -> Result<bool, Error>;
}

pub struct RegistrationActivation<'a, P> {
    pub client: &'a Client,
    pub admissions: &'a Collection<Document>,
    pub settings: &'a Collection<Document>,
    pub schema_version: i64,
    pub port: &'a P,
}

// formal: blocked — Preserve the driver error context and the original validated-marker error. | registration_activation_error_keeps_the_original_kind
pub fn activation_store_error(error: RegistrationActivationError) -> StoreError {
    match error {
        RegistrationActivationError::Driver(error) => {
            StoreError::Unavailable(format!("read capacity activation: {error}"))
        }
        RegistrationActivationError::Unreadable(error) => error,
    }
}

impl<P: RegistrationActivationPort> RegistrationActivation<'_, P> {
    // formal: core — Check the actual marker after the original settings lock, then insert only a missing marker. | registration_capacity_rules::registration_retained_count
    async fn activate_once(
        &self,
        session: &mut ClientSession,
    ) -> Result<(), RegistrationActivationError> {
        self.port.lock_settings(self.settings, session).await?;
        if read_activation(self.admissions, self.schema_version, Some(&mut *session)).await? {
            return Ok(());
        }
        let now = self.port.now().ok_or_else(|| {
            RegistrationActivationError::Unreadable(StoreError::Unavailable(
                "registration activation clock is unavailable".into(),
            ))
        })?;
        let mut document = capacity_key();
        document.extend(doc! {
            "document_schema_version": self.schema_version,
            "count": 0_i64, "activated_at": now,
        });
        self.admissions
            .insert_one(document)
            .session(session)
            .await
            .map_err(RegistrationActivationError::Driver)?;
        Ok(())
    }

    // formal: core — Retry only the original driver failure after attempting the same-session abort. | registration_capacity_rules::registration_activation_retry
    pub async fn activate(&self) -> Result<(), StoreError> {
        if read_activation(self.admissions, self.schema_version, None)
            .await
            .map_err(activation_store_error)?
        {
            return Ok(());
        }
        for attempt in 0..ATTEMPTS {
            self.port.backoff(attempt).await;
            let mut session = self.client.start_session().await.map_err(|error| {
                StoreError::Unavailable(format!("start activation session: {error}"))
            })?;
            if let Err(error) = self.port.start(&mut session).await {
                if is_transient(&error) {
                    continue;
                }
                return Err(StoreError::Unavailable(format!(
                    "start activation: {error}"
                )));
            }
            match self.activate_once(&mut session).await {
                Ok(()) => {
                    if self
                        .port
                        .commit_activation(self.client, self.admissions, &mut session)
                        .await
                        .map_err(|error| {
                            StoreError::Unavailable(format!("commit activation: {error}"))
                        })?
                    {
                        return Ok(());
                    }
                }
                Err(error) => {
                    let _ = self.port.abort(&mut session).await;
                    let driver = match &error {
                        RegistrationActivationError::Driver(error) => {
                            Some(is_transient(error) || is_duplicate_key(error))
                        }
                        RegistrationActivationError::Unreadable(_) => None,
                    };
                    if registration_activation_retry(driver) {
                        continue;
                    }
                    return Err(activation_store_error(error));
                }
            }
        }
        Err(StoreError::Unavailable(
            "registration activation contention exhausted the retry budget".into(),
        ))
    }
}
