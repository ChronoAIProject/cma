//! Explicit lifecycle intents use an additive ledger. A terminal receipt and the
//! existing model's lifecycle transition/event commit together; no runtime IO is
//! performed here. Restarted workers cannot apply the same intent twice.
use super::sandbox_credit_admission_rules::{
    control_credit_target, fresh_credit_lookup, is_revive_control,
};
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
use cma_core_store::sandbox_control_storage::preparation;
use futures_util::TryStreamExt;
use layer2_core::ids::SandboxCommandId;
use layer2_core::sandbox::control::*;
use layer2_core::sandbox::store::{Page, PageRequest};
use mongodb::bson::doc;
use std::sync::Arc;
#[path = "sandbox_transactions/atomic_pause_revive.rs"]
pub(super) mod atomic_pause_revive;
/// The ledger codec lives in Core Store. Startup keeps its own index build policy.
pub(super) mod records {
    pub(super) use cma_core_store::sandbox_control_storage::records::document;
    pub(in crate::store) use cma_core_store::sandbox_control_storage::records::read;
    use mongodb::{bson::Document, Collection};

    pub(in crate::store) async fn ensure_indexes(
        collection: &Collection<Document>,
    ) -> Result<(), layer2_core::StoreError> {
        let indexes = cma_core_store::sandbox_control_storage::records::indexes();
        crate::store::schema::startup_indexes(collection, indexes)
            .await
            .map_err(|_| {
                layer2_core::StoreError::Unavailable("create Sandbox control indexes".into())
            })
    }
}
mod transaction;
pub(super) use records::ensure_indexes;

enum Change<'a> {
    Reserve(
        &'a SandboxControlRecord,
        &'a SandboxControlAuthorization,
        Result<(), layer2_core::admission::AdmissionRefusal>,
        Option<&'a CreditPreflight>,
    ),
    Apply(
        &'a SandboxControlRecord,
        &'a SandboxControlAuthorization,
        Option<&'a CreditPreflight>,
    ),
    Reject(&'a SandboxControlRecord, SandboxControlFailure),
}
impl Change<'_> {
    fn require_current(&self) -> Result<(), SandboxControlError> {
        match self {
            Self::Reserve(_, proof, _, _) | Self::Apply(_, proof, _) => proof
                .require_current()
                .map_err(|_| SandboxControlError::Conflict),
            Self::Reject(..) => Ok(()),
        }
    }
}

pub(in crate::store) enum ApplyError {
    Domain(SandboxControlError),
    Driver(mongodb::error::Error),
}
impl From<SandboxControlError> for ApplyError {
    fn from(value: SandboxControlError) -> Self {
        Self::Domain(value)
    }
}
impl From<mongodb::error::Error> for ApplyError {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}
impl From<super::resource_access::ReadError> for ApplyError {
    fn from(value: super::resource_access::ReadError) -> Self {
        use layer2_core::resource_access::ResourceAccessStoreError;
        match value {
            super::resource_access::ReadError::Driver(error) => Self::Driver(error),
            super::resource_access::ReadError::Domain(error) => Self::Domain(match error {
                ResourceAccessStoreError::NotFound => SandboxControlError::NotFound,
                ResourceAccessStoreError::Corrupt => SandboxControlError::Corrupt,
                ResourceAccessStoreError::Unavailable => SandboxControlError::Unavailable,
                _ => SandboxControlError::Conflict,
            }),
        }
    }
}

#[async_trait::async_trait]
impl SandboxControlStore for MongoSandboxStore {
    async fn reserve_sandbox_control(
        &self,
        record: SandboxControlRecord,
        authorization: Arc<SandboxControlAuthorization>,
        new_commitment: Result<(), layer2_core::admission::AdmissionRefusal>,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        let credit = self
            .control_reservation_credit(&record, &authorization)
            .await;
        self.change_sandbox_control(
            Change::Reserve(&record, &authorization, new_commitment, credit.as_ref()),
            None,
        )
        .await
    }
    async fn sandbox_control(
        &self,
        id: &SandboxCommandId,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError> {
        self.sandbox_controls
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|_| SandboxControlError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }
    async fn queued_sandbox_controls(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxControlRecord>, SandboxControlError> {
        PageRequest::new(page.limit, page.cursor.clone())
            .map_err(|_| SandboxControlError::Invalid)?;
        let mut filter = preparation::available();
        if self
            .empty_discovery
            .empty(
                super::empty_discovery::Kind::Controls,
                &self.sandbox_controls,
                filter.clone(),
            )
            .await
        {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        }
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let mut cursor = self
            .sandbox_controls
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(i64::from(page.limit) + 1)
            .await
            .map_err(|_| SandboxControlError::Unavailable)?;
        let mut items = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|_| SandboxControlError::Unavailable)?
        {
            items.push(records::read(&document)?);
        }
        self.empty_discovery
            .observed(super::empty_discovery::Kind::Controls, items.is_empty());
        let more = items.len() > usize::from(page.limit);
        items.truncate(usize::from(page.limit));
        let next = more.then(|| {
            items
                .last()
                .expect("positive page")
                .envelope
                .command_id
                .to_string()
        });
        Ok(Page { items, next })
    }
    async fn claim_sandbox_control(
        &self,
        id: &SandboxCommandId,
        attempt: &str,
    ) -> Result<Option<SandboxControlRecord>, SandboxControlError> {
        self.sandbox_controls
            .find_one_and_update(preparation::claim_filter(id), preparation::lease(attempt))
            .await
            .map_err(|_| SandboxControlError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }
    async fn renew_sandbox_control(
        &self,
        id: &SandboxCommandId,
        attempt: &str,
    ) -> Result<(), SandboxControlError> {
        let result = self
            .sandbox_controls
            .update_one(
                preparation::held(id, Some(attempt)),
                preparation::lease(attempt),
            )
            .await
            .map_err(|_| SandboxControlError::Unavailable)?;
        if !preparation::rules::preparation_renewal(result.matched_count) {
            return Err(SandboxControlError::Conflict);
        }
        Ok(())
    }
    async fn release_sandbox_control(
        &self,
        id: &SandboxCommandId,
        attempt: &str,
    ) -> Result<(), SandboxControlError> {
        self.sandbox_controls
            .update_one(
                preparation::held(id, Some(attempt)),
                preparation::release_update(),
            )
            .await
            .map_err(|_| SandboxControlError::Unavailable)?;
        Ok(())
    }
    async fn finish_sandbox_control(
        &self,
        record: &SandboxControlRecord,
        attempt: Option<&str>,
        decision: SandboxControlDecision,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        let credit = match &decision {
            SandboxControlDecision::Apply(proof)
                if record.envelope.command == SandboxControl::Revive
                    && self.credit_standing().is_some() =>
            {
                match proof.current_snapshot().await {
                    Ok(snapshot) => {
                        self.lifecycle_revive_credit(&snapshot.lineage.sandbox)
                            .await
                    }
                    Err(_) => None,
                }
            }
            _ => None,
        };
        let change = match &decision {
            SandboxControlDecision::Apply(proof) => Change::Apply(record, proof, credit.as_ref()),
            SandboxControlDecision::Reject(reason) => Change::Reject(record, *reason),
        };
        let result = self.change_sandbox_control(change, attempt).await?;
        if matches!(result.status, SandboxControlStatus::Applied { .. }) {
            self.notify_sandbox_admitted(&result.envelope.sandbox_id);
        }
        Ok(result)
    }
}

impl MongoSandboxStore {
    // formal: blocked — Read the qualified owner and refresh standing only for a new Revive on Paused or Pausing. | MongoDB and authorization | Apply is_revive_control before the snapshot, control_credit_target before the lookup, and fresh_credit_lookup to the lookup result. | durable_revive_reservation_checks_fresh_credit_after_exact_replay
    async fn control_reservation_credit(
        &self,
        record: &SandboxControlRecord,
        authorization: &SandboxControlAuthorization,
    ) -> Option<CreditPreflight> {
        self.credit_standing()?;
        if !is_revive_control(record.envelope.command) {
            return None;
        }
        let snapshot = authorization.current_snapshot().await.ok()?;
        let parent = snapshot.lineage.sandbox;
        if !control_credit_target(record.envelope.command, parent.status) {
            return None;
        }
        let lookup = self
            .sandbox_controls
            .find_one(doc! { "scope": record.envelope.scope(), "key_sha256": &record.key_sha256 })
            .projection(doc! { "_id": 1 })
            .await;
        if !fresh_credit_lookup(&lookup) {
            return None;
        }
        self.fresh_runtime_credit(&parent.owner)
            .await
            .ok()
            .flatten()
    }

    async fn change_sandbox_control(
        &self,
        change: Change<'_>,
        attempt: Option<&str>,
    ) -> Result<SandboxControlRecord, SandboxControlError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            change.require_current()?;
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| SandboxControlError::Unavailable)?;
            let result = match transaction::apply(self, &change, attempt, &mut session).await {
                Ok(result) => result,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    if is_transient(&error) || is_duplicate_key(&error) {
                        tokio::task::yield_now().await;
                        continue;
                    }
                    return Err(SandboxControlError::Unavailable);
                }
            };
            if let Err(error) = change.require_current() {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            // Authorization and queue lifetime include all transaction IO. An
            // unknown commit is recovered from this immutable command identity.
            if matches!(change, Change::Apply(..))
                && matches!(result.status, SandboxControlStatus::Applied { .. })
                && result.expired(&layer2_core::now_rfc3339())?
            {
                let _ = session.abort_guarded().await;
                return Err(SandboxControlError::Conflict);
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(result),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                    return Err(SandboxControlError::Unavailable)
                }
            }
        }
        Err(SandboxControlError::Conflict)
    }
}

/// A queued retire keeps its original admission budget after atomic application.
/// Exact application time joins the retained receipt to the Retiring event.
pub(super) async fn retirement_admission_at(
    store: &MongoSandboxStore,
    id: &layer2_core::SandboxId,
    applied_at: &str,
) -> Result<Option<String>, layer2_core::sandbox::store::SandboxStoreError> {
    use layer2_core::sandbox::store::SandboxStoreError;
    let row = store
        .sandbox_controls
        .find_one(doc! {
            "sandbox_id": id.as_str(), "queued": false,
            "record.envelope.command": "retire", "record.status.status": "applied",
            "record.status.disposition": "scheduled", "record.status.at": applied_at,
        })
        .max_time(std::time::Duration::from_secs(2))
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    row.as_ref()
        .map(records::read)
        .transpose()
        .map(|record| record.map(|record| record.admitted_at))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}
