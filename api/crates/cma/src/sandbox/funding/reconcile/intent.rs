//! Versioned billing-side delivery checkpoint. Lifecycle remains the effect authority.
use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::financial_admission::hold::{HoldAction, HoldIntent, HoldResult},
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::{Deserialize, Serialize};

use super::super::{standing_wire::Decimal, FundingError};

pub(super) const MAX_ATTEMPTS: u8 = 6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ObservationRef {
    pub(super) account_record_id: Document,
    pub(super) observed_at_ms: Decimal,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Delivery {
    pub(super) action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) result: Option<HoldResult>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    #[serde(rename = "_id")]
    id: Document,
    document_schema_version: i64,
    funding_schema_version: i32,
    revision: i64,
    pub(super) current: HoldIntent,
    pub(super) observation_ref: ObservationRef,
    pub(super) delivery: Delivery,
    pub(super) retry_at: i64,
    pub(super) attempts: u8,
}

impl Record {
    pub(super) fn new(
        current: HoldIntent,
        observation_ref: ObservationRef,
        now: i64,
    ) -> Result<Self, FundingError> {
        let action = current.identity().ok_or_else(invalid)?.action;
        if matches!(action, HoldAction::ExpireLease(_)) {
            return Err(invalid());
        }
        Ok(Self {
            id: identity(&current.sandbox_id),
            document_schema_version: 1,
            funding_schema_version: 2,
            revision: 0,
            current,
            observation_ref,
            delivery: Delivery {
                action: action.name(),
                result: None,
            },
            retry_at: now,
            attempts: 0,
        })
    }

    pub(super) fn stage(&mut self, candidate: Self) -> Result<bool, FundingError> {
        let old = &self.current;
        let new = &candidate.current;
        if old.owner != new.owner
            || old.runtime_generation > new.runtime_generation
            || old.expected_sandbox_revision > new.expected_sandbox_revision
            || old.account_ref != new.account_ref
            || old.standing_revision > new.standing_revision
            || self.observation_ref.account_record_id != candidate.observation_ref.account_record_id
            || self.observation_ref.observed_at_ms > candidate.observation_ref.observed_at_ms
        {
            return Err(FundingError::Conflict);
        }
        if old == new && self.observation_ref == candidate.observation_ref {
            return Ok(false);
        }
        if old.standing_revision == new.standing_revision
            && (old.desired != new.desired
                || old.reason != new.reason
                || old.policy_version != new.policy_version)
        {
            return Err(invalid());
        }
        let same_effect = old.identity() == new.identity();
        let lease_changed = old.valid_until_ms != new.valid_until_ms;
        let expiry = self.delivery.action.starts_with("expire_lease:");
        let awaiting_ack = self.attempts < MAX_ATTEMPTS
            && (self.delivery.result.is_none()
                || self.delivery.result == Some(HoldResult::Retryable));
        let renewed_clear = new.desired
            == layer2_core::sandbox::financial_admission::hold::DesiredHold::Eligible
            && lease_changed
            && !awaiting_ack;
        if same_effect
            && !expiry
            && !renewed_clear
            && self.delivery.result != Some(HoldResult::Superseded)
        {
            self.current = candidate.current;
            self.observation_ref = candidate.observation_ref;
        } else {
            let revision = self.revision;
            *self = Self {
                revision,
                ..candidate
            };
        }
        Ok(true)
    }

    pub(super) fn due(
        &mut self,
        now_ms: u64,
        now: i64,
    ) -> Result<Option<HoldIntent>, FundingError> {
        let mut intent = self.current.clone();
        if let Some(expiry) = self.current.expired_lease(now_ms) {
            let action = expiry.identity().ok_or_else(invalid)?.action.name();
            if self.delivery.action != action {
                self.delivery = Delivery {
                    action,
                    result: None,
                };
                self.retry_at = now;
                self.attempts = 0;
            }
            intent = expiry;
        }
        if self.retry_at > now
            || self
                .delivery
                .result
                .as_ref()
                .is_some_and(|result| *result != HoldResult::Retryable)
        {
            return Ok(None);
        }
        if self.attempts >= MAX_ATTEMPTS {
            self.retry_at = self.next_expiry().unwrap_or(i64::MAX);
            return Ok(None);
        }
        self.attempts += 1;
        self.retry_at = now.saturating_add(1_i64 << self.attempts);
        Ok(Some(intent))
    }

    pub(super) fn acknowledge(&mut self, result: HoldResult) {
        if result != HoldResult::Retryable || self.attempts >= MAX_ATTEMPTS {
            self.retry_at = if result == HoldResult::Superseded {
                i64::MAX
            } else {
                self.next_expiry().unwrap_or(i64::MAX)
            };
        }
        self.delivery.result = Some(result);
    }

    fn next_expiry(&self) -> Option<i64> {
        (self.delivery.action == HoldAction::Clear.name())
            .then(|| self.current.valid_until_ms.div_ceil(1000) as i64)
    }

    pub(super) fn validate(&self, sandbox: &SandboxId) -> Result<(), FundingError> {
        let action = self.current.identity().ok_or_else(invalid)?.action;
        let expiry = self
            .current
            .expired_lease(self.current.valid_until_ms)
            .and_then(|intent| intent.identity().map(|identity| identity.action.name()));
        if self.id != identity(sandbox)
            || &self.current.sandbox_id != sandbox
            || self.revision <= 0
            || self.document_schema_version != 1
            || self.funding_schema_version != 2
            || matches!(action, HoldAction::ExpireLease(_))
            || (self.delivery.action != action.name()
                && expiry.as_ref() != Some(&self.delivery.action))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(super) async fn due(
    records: &Collection<Record>,
    now: i64,
) -> Result<Vec<Record>, FundingError> {
    records
        .find(doc! {"funding_schema_version": 2_i32, "retry_at": {"$lte": now}})
        .sort(doc! {"retry_at": 1, "_id": 1})
        .limit(64)
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)
}

pub(super) async fn load(
    records: &Collection<Record>,
    sandbox: &SandboxId,
) -> Result<Option<Record>, FundingError> {
    let row = records
        .find_one(doc! {"_id": identity(sandbox)})
        .await
        .map_err(unavailable)?;
    if let Some(row) = &row {
        row.validate(sandbox)?;
    }
    Ok(row)
}

pub(super) async fn save(
    records: &Collection<Record>,
    row: &mut Record,
) -> Result<bool, FundingError> {
    let mut next = row.clone();
    next.revision = row.revision.checked_add(1).ok_or_else(invalid)?;
    if row.revision == 0 {
        match records.insert_one(&next).await {
            Ok(_) => {}
            Err(error) if crate::store::is_duplicate_key(&error) => return Ok(false),
            Err(error) => return Err(unavailable(error)),
        }
    } else if records
        .replace_one(
            doc! {"_id": &row.id, "revision": row.revision, "funding_schema_version": 2_i32},
            &next,
        )
        .await
        .map_err(unavailable)?
        .matched_count
        != 1
    {
        return Ok(false);
    }
    *row = next;
    Ok(true)
}

fn identity(sandbox: &SandboxId) -> Document {
    doc! {"funding_intent_v2": sandbox.as_str()}
}

fn invalid() -> FundingError {
    FundingError::Invalid("invalid Sandbox financial hold record".into())
}

fn unavailable(_: mongodb::error::Error) -> FundingError {
    FundingError::Retryable("Sandbox financial hold storage unavailable".into())
}

#[cfg(test)]
mod tests;
