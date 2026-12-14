//! Persist a monotonic financial observation without storing a wallet or checkout URL.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use layer2_core::{
    resource_access::{
        ResourceAccessStore, ResourceAccessStoreError, ResourceOwner, ResourceTarget,
    },
    sandbox::financial_admission::{
        hold::{HoldIntent, HoldStanding},
        FinancialAdmission, FinancialAdmissionError, FinancialPayer, RestrictionReason,
        SpendingAction,
    },
    sandbox::store::SandboxStore,
    SandboxId, SubjectId,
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
        Decimal, Observation, OwnerKind, OwnerRef, Reason, Standing, StandingError, SERVICE_ID,
    },
    Sandbox,
};

const ATTEMPTS: usize = 4;
const READ_BUDGET: Duration = Duration::from_secs(2);

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Retained {
    #[serde(rename = "_id")]
    pub(super) id: Document,
    document_schema_version: i64,
    standing_schema_version: i32,
    owner_ref: OwnerRef,
    account_ref: String,
    service_id: String,
    standing_revision: Decimal,
    decision_fingerprint: String,
    pub(super) observed_at_ms: Decimal,
    valid_until_ms: Decimal,
    policy_version: String,
    allowed_actions: Vec<super::standing_wire::Action>,
    #[serde(default)]
    reason_code: Option<Reason>,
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
            reason_code: Some(standing.reason_code),
            usage_watermark: standing.usage_watermark.clone(),
            refresh_after_ms: standing
                .observed_at_ms
                .0
                .saturating_add(5_000)
                .min(i64::MAX as u64) as i64,
        }
    }

    fn matches_owner(&self, owner: &OwnerRef) -> bool {
        self.document_schema_version == 1
            && self.standing_schema_version == 2
            && &self.owner_ref == owner
            && self.id == identity(owner)
            && self.service_id == SERVICE_ID
    }

    fn hold_standing<'a>(&'a self, owner: &'a layer2_core::SubjectId) -> Option<HoldStanding<'a>> {
        let reason = match self.reason_code? {
            Reason::BufferExceeded => Some(RestrictionReason::BufferExceeded),
            Reason::ServiceLimit => Some(RestrictionReason::ServiceLimit),
            Reason::AccountSuspended => Some(RestrictionReason::AccountSuspended),
            Reason::Ok | Reason::WithinNegativeBuffer => None,
        };
        Some(HoldStanding {
            owner,
            account_ref: &self.account_ref,
            standing_revision: self.standing_revision.0,
            policy_version: &self.policy_version,
            valid_until_ms: self.valid_until_ms.0,
            restriction: reason,
        })
    }

    pub(super) fn hold_for(&self, sandbox: &Sandbox, now_ms: u64) -> Option<HoldIntent> {
        if self.owner_ref.subject != sandbox.owner.as_str() || !self.has_live_lease(now_ms) {
            return None;
        }
        HoldIntent::for_observation(sandbox, &self.hold_standing(&sandbox.owner)?)
    }

    fn has_live_lease(&self, now_ms: u64) -> bool {
        self.valid_until_ms.0 > now_ms
            && self.observed_at_ms.0 <= now_ms.saturating_add(super::standing_wire::CLOCK_SKEW_MS)
            && self
                .valid_until_ms
                .0
                .checked_sub(self.observed_at_ms.0)
                .is_some_and(|lease| (1..=super::standing_wire::MAX_LEASE_MS).contains(&lease))
    }

    fn accept(&self, observation: &Observation) -> Result<(), StandingError> {
        let standing = &observation.standing;
        if !self.matches_owner(&standing.owner_ref)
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

    pub(super) async fn sandbox_owner(
        &self,
        id: &SandboxId,
        expected_owner: &SubjectId,
    ) -> Result<Option<OwnerRef>, StandingError> {
        let target = ResourceTarget::Sandbox {
            sandbox_id: id.clone(),
        };
        let snapshot = match self.store.resource_access_snapshot(&target).await {
            Ok(snapshot) => snapshot,
            Err(ResourceAccessStoreError::NotFound) => return Ok(None),
            Err(_) => return Err(StandingError::Unavailable),
        };
        if &snapshot.lineage.sandbox.owner != expected_owner {
            return Ok(None);
        }
        let scope = snapshot
            .scope(&target)
            .map_err(|_| StandingError::Invalid)?;
        let (subject, kind) = match scope.owner {
            ResourceOwner::Person { subject } => (subject, OwnerKind::User),
            ResourceOwner::Organization { subject } => (subject, OwnerKind::Organization),
        };
        Ok(Some(OwnerRef {
            issuer: self.issuer.clone(),
            subject: subject.to_string(),
            kind,
        }))
    }

    fn personal_owner(&self, subject: &SubjectId) -> OwnerRef {
        OwnerRef {
            issuer: self.issuer.clone(),
            subject: subject.to_string(),
            kind: OwnerKind::User,
        }
    }

    pub(super) async fn refresh_if_due(
        &self,
        owner: &OwnerRef,
        reconcile: bool,
    ) -> Result<(bool, Option<Retained>), StandingError> {
        let wall = super::standing::wall_ms()?;
        let now = i64::try_from(wall).map_err(|_| StandingError::Unavailable)?;
        let recent = self
            .records
            .find_one(doc! {
                "_id": identity(owner), "refresh_after_ms": {"$gt": now}
            })
            .await
            .map_err(|_| StandingError::Unavailable)?;
        if let Some(recent) = recent {
            if !recent.matches_owner(owner) {
                return Err(StandingError::Invalid);
            }
            if !reconcile {
                return Ok((false, None));
            }
            // Older rows lack the reason needed to reconstruct C6 authority.
            if recent.reason_code.is_some() && recent.has_live_lease(wall) {
                return Ok((false, Some(recent)));
            }
        }
        let observation = self.refresh(owner, None).await?;
        let stage = reconcile && observation.expires > Instant::now();
        Ok((true, stage.then(|| Retained::new(&observation))))
    }

    pub(super) async fn is_current_hold(
        &self,
        reference: &Document,
        observed_at: Decimal,
        intent: &layer2_core::sandbox::financial_admission::hold::HoldIntent,
    ) -> Result<bool, StandingError> {
        use layer2_core::sandbox::financial_admission::hold::{DesiredHold, HoldReason};
        let row = self
            .records
            .find_one(doc! {"_id": reference})
            .await
            .map_err(|_| StandingError::Unavailable)?;
        Ok(row.is_some_and(|row| {
            let owner = OwnerRef {
                issuer: self.issuer.clone(),
                subject: intent.owner.to_string(),
                kind: row.owner_ref.kind,
            };
            let expected_reason = match row.reason_code {
                Some(Reason::Ok | Reason::WithinNegativeBuffer) => HoldReason::Cleared,
                Some(Reason::BufferExceeded) => HoldReason::BufferExceeded,
                Some(Reason::ServiceLimit | Reason::AccountSuspended) => {
                    HoldReason::PolicyRestricted
                }
                None => return false,
            };
            reference == &identity(&owner)
                && row.matches_owner(&owner)
                && row.account_ref == intent.account_ref
                && row.policy_version == intent.policy_version
                && row.standing_revision.0 == intent.standing_revision
                && row.observed_at_ms == observed_at
                && row.valid_until_ms.0 == intent.valid_until_ms
                && expected_reason == intent.reason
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
        let owner = self.personal_owner(subject);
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
        tokio::time::timeout(READ_BUDGET, self.refresh_within_budget(owner, required))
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
        if initial
            .as_ref()
            .is_some_and(|row| !row.matches_owner(owner))
        {
            return Err(StandingError::Invalid);
        }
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
pub(super) mod golden;
#[cfg(test)]
pub(in crate::sandbox) use golden::ImageUpdateStanding;

pub(super) fn identity(owner: &OwnerRef) -> Document {
    doc! {"standing_v2": SERVICE_ID, "issuer": &owner.issuer, "subject": &owner.subject, "kind": owner.kind.as_str()}
}

#[async_trait::async_trait]
impl FinancialAdmission for FinancialAuthority {
    async fn require_current(
        &self,
        payer: FinancialPayer<'_>,
        action: SpendingAction,
    ) -> Result<(), FinancialAdmissionError> {
        use super::standing_wire::{Action, Reason};
        if !self.enforcement {
            return Ok(());
        }
        let observation = tokio::time::timeout(READ_BUDGET, async {
            let owner = match payer {
                FinancialPayer::Person(subject) => self.personal_owner(subject),
                FinancialPayer::Sandbox { id, owner } => self
                    .sandbox_owner(id, owner)
                    .await?
                    .ok_or(StandingError::Unavailable)?,
            };
            let observation = self.refresh_within_budget(&owner, None).await?;
            if let FinancialPayer::Sandbox { id, owner } = payer {
                let sandbox = self
                    .store
                    .get_sandbox(id)
                    .await
                    .map_err(|_| StandingError::Unavailable)?
                    .filter(|sandbox| &sandbox.owner == owner)
                    .ok_or(StandingError::Unavailable)?;
                // Top-up can admit new work after the hold is cleared on the
                // aggregate. A fresh provider read alone cannot retract a pause.
                if observation.standing.funding_state
                    != super::standing_wire::FundingState::Restricted
                    && sandbox
                        .lifecycle
                        .financial_hold
                        .as_deref()
                        .is_some_and(|hold| &hold.intent().owner == owner && hold.restricted())
                {
                    return Err(StandingError::Unavailable);
                }
            }
            Ok::<_, StandingError>(observation)
        })
        .await
        .map_err(|_| FinancialAdmissionError::Unavailable)?
        .map_err(|_| FinancialAdmissionError::Unavailable)?;
        if observation.expires <= Instant::now() {
            return Err(FinancialAdmissionError::Unavailable);
        }
        let standing = observation.standing;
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
                .map(Box::new)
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
