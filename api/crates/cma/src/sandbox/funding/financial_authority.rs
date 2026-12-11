//! Persist a monotonic financial observation without storing a wallet or checkout URL.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use layer2_core::sandbox::financial_admission::{
    FinancialAdmission, FinancialAdmissionError, RestrictionReason, SpendingAction,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::{Deserialize, Serialize};

use crate::{config::SandboxFinancialConfig, store::MongoSandboxStore};

use super::{
    standing::StandingClient,
    standing_wire::{
        Decimal, Observation, OwnerKind, OwnerRef, Standing, StandingError, SERVICE_ID,
    },
};

const ATTEMPTS: usize = 4;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Retained {
    #[serde(rename = "_id")]
    id: Document,
    document_schema_version: i64,
    standing_schema_version: i32,
    owner_ref: OwnerRef,
    account_ref: String,
    service_id: String,
    standing_revision: Decimal,
    decision_fingerprint: String,
    observed_at_ms: Decimal,
    valid_until_ms: Decimal,
    policy_version: String,
    allowed_actions: Vec<super::standing_wire::Action>,
    usage_watermark: String,
    refresh_after_ms: i64,
}

impl Retained {
    fn new(observation: &Observation) -> Self {
        let standing = &observation.standing;
        Self {
            id: identity(&standing.owner_ref),
            document_schema_version: 1,
            standing_schema_version: 2,
            owner_ref: standing.owner_ref.clone(),
            account_ref: standing.account_ref.clone(),
            service_id: standing.service_id.clone(),
            standing_revision: standing.standing_revision,
            decision_fingerprint: observation.fingerprint.clone(),
            observed_at_ms: standing.observed_at_ms,
            valid_until_ms: standing.valid_until_ms,
            policy_version: standing.policy_version.clone(),
            allowed_actions: standing.allowed_actions.clone(),
            usage_watermark: standing.usage_watermark.clone(),
            refresh_after_ms: standing
                .observed_at_ms
                .0
                .saturating_add(5_000)
                .min(i64::MAX as u64) as i64,
        }
    }

    fn accept(&self, observation: &Observation) -> Result<(), StandingError> {
        let standing = &observation.standing;
        if self.standing_schema_version != 2
            || self.document_schema_version != 1
            || self.owner_ref != standing.owner_ref
            || self.service_id != standing.service_id
            || self.account_ref != standing.account_ref
            || standing.standing_revision < self.standing_revision
            || standing.observed_at_ms < self.observed_at_ms
        {
            return Err(StandingError::RevisionUnavailable);
        }
        if self.standing_revision == standing.standing_revision
            && (self.decision_fingerprint != observation.fingerprint
                || (self.observed_at_ms == standing.observed_at_ms
                    && self.valid_until_ms != standing.valid_until_ms))
        {
            return Err(StandingError::Invalid);
        }
        Ok(())
    }
}

pub(crate) struct FinancialAuthority {
    client: StandingClient,
    records: Collection<Retained>,
    pub(super) store: Arc<MongoSandboxStore>,
    issuer: String,
    enforcement: bool,
}

impl FinancialAuthority {
    pub(crate) fn admission(self: &Arc<Self>) -> Option<Arc<dyn FinancialAdmission>> {
        self.enforcement
            .then(|| -> Arc<dyn FinancialAdmission> { self.clone() })
    }

    pub(crate) fn new(
        config: SandboxFinancialConfig,
        store: Arc<MongoSandboxStore>,
    ) -> Result<Arc<Self>, String> {
        Self::with_client(config, store, StandingClient::new)
    }

    fn with_client(
        config: SandboxFinancialConfig,
        store: Arc<MongoSandboxStore>,
        client: impl FnOnce(SandboxFinancialConfig) -> Result<StandingClient, String>,
    ) -> Result<Arc<Self>, String> {
        // Lifecycle and provider cutover readiness require independent proof.
        if config.enforce {
            return Err("Sandbox financial enforcement requires approved C6 lifecycle and single-writer readiness".into());
        }
        let issuer = config.issuer.clone();
        let enforcement = config.enforce;
        Ok(Arc::new(Self {
            client: client(config)?,
            records: store.sandbox_standing_records().clone_with_type(),
            store,
            issuer,
            enforcement,
        }))
    }

    pub(super) async fn refresh_if_due(
        &self,
        subject: &layer2_core::SubjectId,
    ) -> Result<Option<Observation>, StandingError> {
        let owner = OwnerRef {
            issuer: self.issuer.clone(),
            subject: subject.to_string(),
            kind: OwnerKind::User,
        };
        let now =
            i64::try_from(super::standing::wall_ms()?).map_err(|_| StandingError::Unavailable)?;
        let recent = self
            .records
            .find_one(doc! {
                "_id": identity(&owner), "refresh_after_ms": {"$gt": now}
            })
            .await
            .map_err(|_| StandingError::Unavailable)?;
        if recent.is_some() {
            return Ok(None);
        }
        self.refresh(&owner, None).await.map(Some)
    }

    pub(super) async fn is_current_hold(
        &self,
        reference: &Document,
        observed_at: Decimal,
        intent: &layer2_core::sandbox::financial_admission::hold::HoldIntent,
    ) -> Result<bool, StandingError> {
        use layer2_core::sandbox::financial_admission::hold::DesiredHold;
        let owner = OwnerRef {
            issuer: self.issuer.clone(),
            subject: intent.owner.to_string(),
            kind: OwnerKind::User,
        };
        if reference != &identity(&owner) {
            return Ok(false);
        }
        let row = self
            .records
            .find_one(doc! {"_id": reference})
            .await
            .map_err(|_| StandingError::Unavailable)?;
        Ok(row.is_some_and(|row| {
            row.document_schema_version == 1
                && row.standing_schema_version == 2
                && row.owner_ref == owner
                && row.service_id == SERVICE_ID
                && row.account_ref == intent.account_ref
                && row.policy_version == intent.policy_version
                && row.standing_revision.0 == intent.standing_revision
                && row.observed_at_ms == observed_at
                && row.valid_until_ms.0 == intent.valid_until_ms
                && (intent.desired == DesiredHold::Eligible)
                    == row
                        .allowed_actions
                        .contains(&super::standing_wire::Action::ContinueCompute)
        }))
    }

    pub(crate) async fn owner_observation(
        &self,
        subject: &layer2_core::SubjectId,
        minimum: Option<u64>,
    ) -> Result<Option<Standing>, StandingError> {
        if !self.enforcement {
            return Ok(None);
        }
        let owner = OwnerRef {
            issuer: self.issuer.clone(),
            subject: subject.to_string(),
            kind: OwnerKind::User,
        };
        let result = self.refresh(&owner, minimum.map(Decimal)).await?;
        if result.expires <= Instant::now() {
            return Err(StandingError::Unavailable);
        }
        Ok(Some(result.standing))
    }

    pub(super) async fn refresh(
        &self,
        owner: &OwnerRef,
        required: Option<Decimal>,
    ) -> Result<Observation, StandingError> {
        tokio::time::timeout(
            Duration::from_secs(2),
            self.refresh_within_budget(owner, required),
        )
        .await
        .map_err(|_| StandingError::Unavailable)?
    }

    async fn refresh_within_budget(
        &self,
        owner: &OwnerRef,
        required: Option<Decimal>,
    ) -> Result<Observation, StandingError> {
        let key = doc! {"_id": identity(owner)};
        let initial = self
            .records
            .find_one(key.clone())
            .await
            .map_err(|_| StandingError::Unavailable)?;
        let minimum = required.max(initial.map(|row| row.standing_revision));
        let observed = self.client.read(owner, minimum).await?;
        let next = Retained::new(&observed);
        for _ in 0..ATTEMPTS {
            if let Some(prior) = self
                .records
                .find_one(key.clone())
                .await
                .map_err(|_| StandingError::Unavailable)?
            {
                prior.accept(&observed)?;
                let mut filter = key.clone();
                filter.insert("standing_revision", prior.standing_revision.0.to_string());
                filter.insert("observed_at_ms", prior.observed_at_ms.0.to_string());
                filter.insert("decision_fingerprint", &prior.decision_fingerprint);
                let saved = self
                    .records
                    .replace_one(filter, &next)
                    .await
                    .map_err(|_| StandingError::Unavailable)?;
                if saved.matched_count == 1 {
                    return Ok(observed);
                }
            } else {
                match self.records.insert_one(&next).await {
                    Ok(_) => return Ok(observed),
                    Err(error) if crate::store::is_duplicate_key(&error) => {}
                    Err(_) => return Err(StandingError::Unavailable),
                }
            }
        }
        Err(StandingError::RevisionUnavailable)
    }
}

#[cfg(test)]
mod golden;

pub(super) fn identity(owner: &OwnerRef) -> Document {
    doc! {"standing_v2": SERVICE_ID, "issuer": &owner.issuer, "subject": &owner.subject, "kind": owner.kind.as_str()}
}

#[async_trait::async_trait]
impl FinancialAdmission for FinancialAuthority {
    async fn require_current(
        &self,
        owner: &layer2_core::SubjectId,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        use super::standing_wire::{Action, Reason};
        let Some(standing) = self
            .owner_observation(owner, None)
            .await
            .map_err(|_| FinancialAdmissionError::Unavailable)?
        else {
            return Ok(());
        };
        let action = match action {
            SpendingAction::CreateSandbox => Action::CreateSandbox,
            SpendingAction::ResumeSandbox => Action::ResumeSandbox,
            SpendingAction::NewConversation => Action::NewConversation,
            SpendingAction::ContinueCompute => Action::ContinueCompute,
        };
        if standing.allowed_actions.contains(&action) {
            return Ok(());
        }
        let reason = match standing.reason_code {
            Reason::BufferExceeded => RestrictionReason::BufferExceeded,
            Reason::ServiceLimit => RestrictionReason::ServiceLimit,
            Reason::AccountSuspended => RestrictionReason::AccountSuspended,
            Reason::Ok | Reason::WithinNegativeBuffer => {
                return Err(FinancialAdmissionError::Unavailable)
            }
        };
        Err(FinancialAdmissionError::Restricted {
            reason,
            account_ref: standing.account_ref,
            standing_revision: standing.standing_revision.0,
            top_up_url: reqwest::Url::parse(&standing.top_up_url)
                .map_err(|_| FinancialAdmissionError::Unavailable)?,
        })
    }
}

#[async_trait::async_trait]
impl layer1_public::rest::sandbox_standing::StandingReader for FinancialAuthority {
    async fn read(
        &self,
        owner: &layer2_core::SubjectId,
        minimum: Option<u64>,
    ) -> Result<Option<serde_json::Value>, layer1_public::rest::sandbox_standing::StandingUnavailable>
    {
        use layer1_public::rest::sandbox_standing::StandingUnavailable;
        self.owner_observation(owner, minimum)
            .await
            .map_err(|_| StandingUnavailable)?
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| StandingUnavailable)
    }
}
