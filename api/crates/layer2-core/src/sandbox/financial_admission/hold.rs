//! Fenced financial intent sent to the owner of Sandbox lifecycle effects.
use serde::{Deserialize, Serialize};

use crate::{SandboxId, SubjectId};

mod lifecycle;
pub use lifecycle::LifecycleFinancialHold;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesiredHold {
    Restricted,
    Eligible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    BufferExceeded,
    FundingUnavailable,
    PolicyRestricted,
    Cleared,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldIntent {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    #[serde(with = "decimal")]
    pub runtime_generation: u64,
    #[serde(with = "decimal")]
    pub expected_sandbox_revision: u64,
    pub account_ref: String,
    #[serde(with = "decimal")]
    pub standing_revision: u64,
    pub policy_version: String,
    pub desired: DesiredHold,
    pub reason: HoldReason,
    #[serde(with = "decimal")]
    pub valid_until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldAction {
    Restrict,
    Clear,
    ExpireLease(u64),
}

impl HoldAction {
    pub fn name(self) -> String {
        match self {
            Self::Restrict => "restrict".into(),
            Self::Clear => "clear".into(),
            Self::ExpireLease(until) => format!("expire_lease:{until}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct HoldIdentity<'a> {
    pub sandbox: &'a SandboxId,
    pub generation: u64,
    pub account: &'a str,
    pub standing_revision: u64,
    pub action: HoldAction,
}

/// The producer has verified this account observation and its local lease.
pub struct HoldStanding<'a> {
    pub owner: &'a SubjectId,
    pub account_ref: &'a str,
    pub standing_revision: u64,
    pub policy_version: &'a str,
    pub valid_until_ms: u64,
    pub restriction: Option<super::RestrictionReason>,
}

impl HoldIntent {
    pub fn delivery_key(&self) -> Option<crate::operation_keys::DerivedOpKey> {
        let identity = self.identity()?;
        Some(
            crate::operation_keys::DeterministicKeyTree::financial_hold_key(
                identity.sandbox.as_str(),
                identity.generation,
                identity.account,
                identity.standing_revision,
                &identity.action.name(),
            ),
        )
    }

    pub fn for_observation(
        sandbox: &super::super::Sandbox,
        standing: &HoldStanding<'_>,
    ) -> Option<Self> {
        if standing.owner != &sandbox.owner {
            return None;
        }
        let runtime_generation = runtime_generation(sandbox)?;
        let (desired, reason) = match standing.restriction {
            Some(super::RestrictionReason::BufferExceeded) => {
                (DesiredHold::Restricted, HoldReason::BufferExceeded)
            }
            Some(
                super::RestrictionReason::ServiceLimit | super::RestrictionReason::AccountSuspended,
            ) => (DesiredHold::Restricted, HoldReason::PolicyRestricted),
            None => (DesiredHold::Eligible, HoldReason::Cleared),
        };
        Some(Self {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            runtime_generation,
            expected_sandbox_revision: sandbox.revision,
            account_ref: standing.account_ref.into(),
            standing_revision: standing.standing_revision,
            policy_version: standing.policy_version.into(),
            desired,
            reason,
            valid_until_ms: standing.valid_until_ms,
        })
    }

    pub fn expired_lease(&self, now_ms: u64) -> Option<Self> {
        if self.identity()?.action != HoldAction::Clear || now_ms < self.valid_until_ms {
            return None;
        }
        Some(Self {
            desired: DesiredHold::Restricted,
            reason: HoldReason::FundingUnavailable,
            ..self.clone()
        })
    }

    pub fn identity(&self) -> Option<HoldIdentity<'_>> {
        let action = match (self.desired, self.reason) {
            (
                DesiredHold::Restricted,
                HoldReason::BufferExceeded | HoldReason::PolicyRestricted,
            ) => HoldAction::Restrict,
            (DesiredHold::Restricted, HoldReason::FundingUnavailable) => {
                HoldAction::ExpireLease(self.valid_until_ms)
            }
            (DesiredHold::Eligible, HoldReason::Cleared) => HoldAction::Clear,
            _ => return None,
        };
        Some(HoldIdentity {
            sandbox: &self.sandbox_id,
            generation: self.runtime_generation,
            account: &self.account_ref,
            standing_revision: self.standing_revision,
            action,
        })
    }

    /// A later lease at the same financial revision supersedes its former timer.
    pub fn matches_runtime(
        &self,
        sandbox: &super::super::Sandbox,
        current: &Self,
        now_ms: u64,
    ) -> bool {
        self.matches_target(sandbox)
            && self.expected_sandbox_revision == sandbox.revision
            && match self.identity().map(|identity| identity.action) {
                Some(HoldAction::Restrict) => self == current,
                Some(HoldAction::Clear) => self == current && now_ms < self.valid_until_ms,
                Some(HoldAction::ExpireLease(_)) => {
                    current.expired_lease(now_ms).as_ref() == Some(self)
                }
                None => false,
            }
    }

    pub fn matches_target(&self, sandbox: &super::super::Sandbox) -> bool {
        self.sandbox_id == sandbox.id
            && self.owner == sandbox.owner
            && runtime_generation(sandbox) == Some(self.runtime_generation)
    }
}

fn runtime_generation(sandbox: &super::super::Sandbox) -> Option<u64> {
    sandbox
        .runtime
        .as_ref()
        .or(sandbox.lifecycle.suspended_runtime.as_deref())
        .and_then(|binding| binding.provision_generation)
        .filter(|generation| *generation >= sandbox.lifecycle.runtime_generation_high_water)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum HoldResult {
    Accepted { operation_id: String },
    AlreadyApplied,
    Superseded,
    Retryable,
}

#[async_trait::async_trait]
pub trait FundingControl: Send + Sync {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult;
}

mod decimal {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let number: i64 = raw.parse().map_err(D::Error::custom)?;
        if number < 0 || number.to_string() != raw {
            return Err(D::Error::custom(
                "expected a canonical unsigned decimal string",
            ));
        }
        Ok(number as u64)
    }
}
