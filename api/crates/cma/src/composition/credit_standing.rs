//! Wire owner standing to the existing producer credentials and caller sessions.

use crate::{config::Config, producer_token::ProducerTokenProvider, store::MongoStores};
use async_trait::async_trait;
use cma_auth::auth::account_notices::{CreditHintSink, CreditHintUnavailable, CreditStandingHint};
use cma_core_store::credit_standing::{
    CreditAdmission, CreditObservation, CreditPreflight, CreditRead, CreditStart, CreditStopTarget,
    OwnerCreditStanding,
};
use cma_notifications::store::AutomaticNotifications;
use cma_usage::credit_standing::{
    may_start, must_pause, CreditStanding as SavedStanding, CreditStandingStore,
    CreditStandingStoreError, NyxIdStandingAnswer, NyxIdStandingClient, NyxIdStandingError,
    StandingEvidence, StandingRead, StandingUpdate, StartDecision,
};
use layer2_core::SubjectId;
use mongodb::{
    error::{Error, Result},
    ClientSession, Database,
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod tests;
mod worker;
mod write;
pub(crate) use worker::CreditRefreshWorker;

pub(super) struct CreditStanding {
    issuer: String,
    service_id: String,
    database: Database,
    remote: NyxIdStandingClient,
    tokens: Arc<dyn ProducerTokenProvider>,
    hint_recorded: tokio::sync::Notify,
    exhaustion_notices: Option<AutomaticNotifications>,
}

pub(super) async fn compose(
    config: &Config,
    stores: &MongoStores,
) -> std::result::Result<Option<Arc<CreditStanding>>, String> {
    let Some(service_id) = &config.credit_stop_service_id else {
        return Ok(None);
    };
    let capture = config
        .usage_capture
        .as_ref()
        .ok_or("credit stop requires an owner issuer")?;
    let producer = config
        .usage_export
        .as_ref()
        .ok_or("credit stop requires the usage producer settings")?;
    let database = stores.runtime_switch_database();
    crate::store::MongoSandboxStore::require_credit_standing(&database).await?;
    let exhaustion_notices = if config.features.automatic_notifications {
        let collection = cma_notifications::rules::notification_schema().items;
        database
            .list_collection_names()
            .filter(mongodb::bson::doc! { "name": collection })
            .await
            .map_err(|error| format!("credit notification schema unavailable: {error}"))?
            .first()
            .ok_or("credit notices require the notification schema")?;
        Some(AutomaticNotifications::new(&database))
    } else {
        None
    };
    let standing = CreditStanding {
        issuer: capture.owner_issuer.clone(),
        service_id: service_id.clone(),
        database,
        remote: NyxIdStandingClient::new(
            &producer.base_url,
            capture.owner_issuer.clone(),
            service_id.clone(),
        )
        .map_err(|_| "could not configure the credit standing client")?,
        tokens: crate::sandbox_usage_export::producer_tokens(producer)?,
        hint_recorded: tokio::sync::Notify::new(),
        exhaustion_notices,
    };
    Ok(Some(Arc::new(standing)))
}

impl CreditStanding {
    pub(super) fn issuer(&self) -> &str {
        &self.issuer
    }

    fn store(&self, database: &Database) -> CreditStandingStore {
        CreditStandingStore::new(database, self.issuer.clone(), self.service_id.clone())
    }

    fn store_for_session(&self, session: &ClientSession) -> CreditStandingStore {
        self.store(&session.client().database(self.database.name()))
    }

    async fn fetch(&self, payer: &str) -> Option<NyxIdStandingAnswer> {
        let Ok(token) = self.tokens.token().await else {
            return None;
        };
        match self.remote.read(token.bearer(), payer).await {
            Ok(answer) => Some(answer),
            Err(NyxIdStandingError::Unauthorized) => {
                let Ok(Some(replacement)) = self.tokens.rejected(&token).await else {
                    return None;
                };
                self.remote.read(replacement.bearer(), payer).await.ok()
            }
            Err(NyxIdStandingError::Unavailable | NyxIdStandingError::Invalid) => None,
        }
    }

    async fn refresh(&self, payer: &SubjectId) -> Result<Option<StandingRead>> {
        let store = self.store(&self.database);
        let Some(answer) = self.fetch(payer.as_str()).await else {
            let standing = store.read(payer.as_str()).await.map_err(driver)?;
            return Ok(Some(StandingRead::Unknown(standing)));
        };
        let outcome = self
            .write_for_payer(payer, write::StandingWrite::Answer(answer.evidence))
            .await?;
        if let Some(StandingUpdate::Stored(standing)) = outcome {
            return Ok(Some(StandingRead::Refreshed(standing)));
        }
        if outcome.is_none() {
            return Ok(None);
        }
        // A rejected response supplies no fresh evidence.
        let standing = store.read(payer.as_str()).await.map_err(driver)?;
        Ok(Some(StandingRead::Unknown(standing)))
    }
}

#[async_trait]
impl CreditHintSink for CreditStanding {
    async fn record_hint(
        &self,
        hint: CreditStandingHint,
    ) -> std::result::Result<(), CreditHintUnavailable> {
        let stored = self
            .write_for_payer(&hint.owner, write::StandingWrite::Hint(hint.revision))
            .await
            .map_err(|_| CreditHintUnavailable)?;
        if stored.is_some() {
            self.hint_recorded.notify_one();
        }
        Ok(())
    }
}

#[async_trait]
impl OwnerCreditStanding for CreditStanding {
    // formal: no decision — Borrow the configured Sandbox billing service identity.
    fn credit_stop_service(&self) -> Option<&str> {
        Some(&self.service_id)
    }

    async fn preflight(&self, payer: &SubjectId, start: CreditStart) -> Result<CreditPreflight> {
        let cached = self
            .store(&self.database)
            .read(payer.as_str())
            .await
            .map_err(driver)?;
        let resume = start == CreditStart::FreshRuntime;
        let read = if may_start(true, StandingRead::Cached(cached), clock()?, resume)
            == StartDecision::Allow
        {
            CreditRead::Cached
        } else {
            match self.refresh(payer).await? {
                Some(StandingRead::Cached(_)) => CreditRead::Cached,
                Some(StandingRead::Refreshed(standing)) => {
                    standing.last.map_or(CreditRead::Unavailable, |answer| {
                        CreditRead::Refreshed(observation(answer))
                    })
                }
                Some(StandingRead::Unknown(_)) => CreditRead::Unknown,
                None => CreditRead::Unavailable,
            }
        };
        Ok(CreditPreflight {
            payer: payer.clone(),
            start,
            read,
        })
    }

    async fn read_admission_in_session(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        preflight: &CreditPreflight,
        now_ms: u64,
    ) -> Result<CreditAdmission> {
        if &preflight.payer != payer {
            return Ok(CreditAdmission::Unavailable);
        }
        let store = self.store_for_session(session);
        let read = match preflight.read {
            CreditRead::Unavailable => return Ok(CreditAdmission::Unavailable),
            CreditRead::Unknown => store
                .unknown_in_session(session, payer.as_str())
                .await
                .map_err(driver)?,
            CreditRead::Cached | CreditRead::Refreshed(_) => {
                let current = store
                    .read_in_session(session, payer.as_str())
                    .await
                    .map_err(driver)?;
                match preflight.read {
                    CreditRead::Refreshed(expected) if matches_observation(current, expected) => {
                        StandingRead::Refreshed(current)
                    }
                    _ => StandingRead::Cached(current),
                }
            }
        };
        let resume = preflight.start == CreditStart::FreshRuntime;
        Ok(match may_start(true, read, now_ms, resume) {
            StartDecision::Allow => CreditAdmission::Allowed,
            StartDecision::Refuse => CreditAdmission::Restricted,
            StartDecision::Refresh | StartDecision::Unavailable => CreditAdmission::Unavailable,
        })
    }

    async fn refresh_restriction(&self, payer: &SubjectId) -> Result<Option<CreditObservation>> {
        let Some(read) = self.refresh(payer).await? else {
            return Ok(None);
        };
        if !must_pause(true, read, clock()?) {
            return Ok(None);
        }
        match read {
            StandingRead::Refreshed(standing) => Ok(standing.last.map(observation)),
            StandingRead::Cached(_) | StandingRead::Unknown(_) => Ok(None),
        }
    }

    async fn fence_credit_stop_in_session(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        restricted: CreditObservation,
        _target: &CreditStopTarget,
        now_ms: u64,
    ) -> Result<bool> {
        let store = self.store_for_session(session);
        let current = store
            .read_in_session(session, payer.as_str())
            .await
            .map_err(driver)?;
        if !matches_observation(current, restricted) {
            return Ok(false);
        }
        store
            .fence_credit_stop_in_session(
                session,
                payer.as_str(),
                StandingRead::Refreshed(current),
                now_ms,
            )
            .await
            .map_err(driver)
    }
}

fn observation(answer: StandingEvidence) -> CreditObservation {
    CreditObservation {
        revision: answer.revision,
        restricted_since_revision: answer.restricted_since_revision,
        observed_at_ms: answer.observed_at_ms,
        valid_until_ms: answer.valid_until_ms,
    }
}

fn matches_observation(current: SavedStanding, expected: CreditObservation) -> bool {
    current.highest_revision == expected.revision && current.last.map(observation) == Some(expected)
}

fn clock() -> Result<u64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Error::custom)?;
    u64::try_from(elapsed.as_millis()).map_err(Error::custom)
}

fn driver(error: CreditStandingStoreError) -> Error {
    match error {
        CreditStandingStoreError::Driver(error) => error,
        other => Error::custom(other),
    }
}

#[async_trait::async_trait]
impl crate::store::sandbox_usage::checkpoint::LowCheckpointOwners for CreditStanding {
    async fn page(
        &self,
        after: &str,
    ) -> std::result::Result<
        crate::store::sandbox_usage::checkpoint::LowCheckpointPage,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use crate::store::sandbox_usage::checkpoint::{LowCheckpointOwner, LowCheckpointPage};
        use layer2_core::sandbox::store::SandboxStoreError;
        let now = clock().map_err(|_| {
            SandboxStoreError::Unavailable("credit standing clock unavailable".into())
        })?;
        let page = self
            .store(&self.database)
            .low_owner_page(after, now)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("paced usage owner scan unavailable".into())
            })?;
        Ok(LowCheckpointPage {
            next_after: page.next_after,
            owners: page
                .owners
                .into_iter()
                .map(|owner| LowCheckpointOwner {
                    payer: owner.payer,
                    valid_until_ms: owner.valid_until_ms,
                })
                .collect(),
        })
    }
}

#[async_trait]
impl layer2_core::sandbox::runtime_credit::RuntimeCreditGate for CreditStanding {
    async fn require_runtime_credit(
        &self,
        payer: &SubjectId,
    ) -> std::result::Result<(), layer2_core::sandbox::runtime_credit::RuntimeCreditRefusal> {
        use layer2_core::sandbox::runtime_credit::RuntimeCreditRefusal;

        let preflight = self
            .preflight(payer, CreditStart::Ordinary)
            .await
            .map_err(|_| RuntimeCreditRefusal::Unavailable)?;
        let current = self
            .store(&self.database)
            .read(payer.as_str())
            .await
            .map_err(|_| RuntimeCreditRefusal::Unavailable)?;
        let read = match preflight.read {
            CreditRead::Unavailable => return Err(RuntimeCreditRefusal::Unavailable),
            CreditRead::Unknown => StandingRead::Unknown(current),
            CreditRead::Refreshed(expected) if matches_observation(current, expected) => {
                StandingRead::Refreshed(current)
            }
            CreditRead::Cached | CreditRead::Refreshed(_) => StandingRead::Cached(current),
        };
        let now = clock().map_err(|_| RuntimeCreditRefusal::Unavailable)?;
        match may_start(true, read, now, false) {
            StartDecision::Allow => Ok(()),
            StartDecision::Refuse => Err(RuntimeCreditRefusal::Restricted),
            StartDecision::Refresh | StartDecision::Unavailable => {
                Err(RuntimeCreditRefusal::Unavailable)
            }
        }
    }

    async fn require_cached_credit(
        &self,
        payer: &SubjectId,
    ) -> std::result::Result<(), layer2_core::sandbox::runtime_credit::RuntimeCreditRefusal> {
        use layer2_core::sandbox::runtime_credit::RuntimeCreditRefusal;

        let current = self
            .store(&self.database)
            .read(payer.as_str())
            .await
            .map_err(|_| RuntimeCreditRefusal::Unavailable)?;
        let now = clock().map_err(|_| RuntimeCreditRefusal::Unavailable)?;
        match may_start(true, StandingRead::Unknown(current), now, false) {
            StartDecision::Allow => Ok(()),
            StartDecision::Refuse => Err(RuntimeCreditRefusal::Restricted),
            StartDecision::Refresh | StartDecision::Unavailable => {
                Err(RuntimeCreditRefusal::Unavailable)
            }
        }
    }
}
