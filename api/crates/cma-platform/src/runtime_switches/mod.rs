//! Runtime settings commands and persistence contract.

use std::{collections::BTreeSet, time::Instant};

use cma_runtime_policy::{
    ContractError, Revision, RuntimeSwitchKey, SnapshotVersion, SwitchValues, ValidatedSnapshot,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::rules::MAX_HISTORY_PAGE;
use crate::SubjectId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    Configure,
    RestoreDefault,
    Rollback,
    Initialize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeId {
    pub epoch: Uuid,
    pub operation_id: Uuid,
}

impl ChangeId {
    // formal: core — Carry both uuid::Uuid values into the nonzero rule and map refusal to InvalidChange. | rules::switch_change_id_allowed
    pub fn validate(self) -> Result<Self, SwitchFailure> {
        if !crate::rules::switch_change_id_allowed(
            self.epoch.as_u128(),
            self.operation_id.as_u128(),
        ) {
            return Err(SwitchFailure::InvalidChange);
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeCommand {
    pub expected_epoch: Uuid,
    pub expected_revision: Revision,
    pub operation_id: Uuid,
    pub set: SwitchValues,
    pub reset_keys: Vec<RuntimeSwitchKey>,
    pub reason_code: ReasonCode,
    pub issue_number: Option<u32>,
}

impl ChangeCommand {
    pub fn id(&self) -> ChangeId {
        ChangeId {
            epoch: self.expected_epoch,
            operation_id: self.operation_id,
        }
    }

    /// Canonical order makes equivalent reset lists replay the same operation.
    // Open proof — Bind the BTreeSet and SwitchValues observations to the admission rule and prove reset ordering.
    pub fn validate(mut self) -> Result<Self, SwitchFailure> {
        use crate::rules::{switch_change_allowed, SwitchChangeFacts};

        self.id().validate()?;
        let reset: BTreeSet<_> = self.reset_keys.iter().copied().collect();
        if !switch_change_allowed(SwitchChangeFacts {
            has_set_values: !self.set.is_empty(),
            reset_count: self.reset_keys.len(),
            distinct_reset_count: reset.len(),
            has_inactive_keys: self.set.iter().any(|(key, _)| !key.active())
                || reset.iter().any(|key| !key.active()),
            sets_and_resets_same_key: reset.iter().any(|&key| self.set.get(key).is_some()),
            initializing: self.reason_code == ReasonCode::Initialize,
            issue: self.issue_number,
        }) {
            return Err(SwitchFailure::InvalidChange);
        }
        self.reset_keys.sort_unstable();
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedChange {
    command: ChangeCommand,
    actor: SubjectId,
}

impl AuthorizedChange {
    // formal: no decision — Borrow the authorized command unchanged.
    pub fn command(&self) -> &ChangeCommand {
        &self.command
    }
    // formal: no decision — Borrow the actor recorded during authorization.
    pub fn actor(&self) -> &SubjectId {
        &self.actor
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSwitches {
    pub version: SnapshotVersion,
    pub overrides: SwitchValues,
}

impl StoredSwitches {
    pub fn snapshot(&self) -> Result<ValidatedSnapshot, ContractError> {
        ValidatedSnapshot::from_overrides(self.version.clone(), &self.overrides)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BooleanDiff {
    pub key: RuntimeSwitchKey,
    pub before_override: Option<bool>,
    pub after_override: Option<bool>,
    pub before_effective: bool,
    pub after_effective: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeReceipt {
    pub id: ChangeId,
    pub version: SnapshotVersion,
    pub actor: SubjectId,
    pub committed_at_ms: i64,
    pub reason_code: ReasonCode,
    pub issue_number: Option<u32>,
    pub diff: Vec<BooleanDiff>,
}

pub struct ChangeResult {
    pub receipt: ChangeReceipt,
    /// Present when the store has a newly confirmed snapshot to install.
    /// A replay can still return its durable receipt after a later change.
    pub installation: Option<ConfirmedSwitches>,
}

pub struct ConfirmedSwitches {
    pub snapshot: ValidatedSnapshot,
    pub observed_since: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SwitchFailure {
    #[error("forbidden")]
    Forbidden,
    #[error("invalid runtime switch change")]
    InvalidChange,
    #[error("runtime switch editing is disabled")]
    WritesDisabled,
    #[error("runtime switch source is not initialized")]
    Uninitialized,
    #[error("runtime switch data or storage schema is incompatible")]
    Malformed,
    #[error("runtime switch storage is temporarily unavailable")]
    Unavailable,
    #[error("runtime switch version changed")]
    VersionConflict,
    #[error("operation ID already recorded a different request")]
    OperationConflict,
    #[error("the runtime switch change is not yet confirmed")]
    Unknown(ChangeId),
}

#[async_trait::async_trait]
pub trait RuntimeSwitchStore: Send + Sync {
    async fn read(&self) -> Result<StoredSwitches, SwitchFailure>;
    async fn change(&self, change: AuthorizedChange) -> Result<ChangeResult, SwitchFailure>;
    async fn receipt(&self, id: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure>;
    async fn history(
        &self,
        epoch: Uuid,
        after: Revision,
        limit: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure>;
}

mod service;
pub use service::{RuntimeSwitchService, SwitchStatus};

pub mod memory;

#[cfg(test)]
mod tests;

impl AuthorizedChange {
    pub fn request_digest(&self) -> Result<String, SwitchFailure> {
        use sha2::{Digest, Sha256};
        let bytes = serde_json::to_vec(&(&self.actor, &self.command))
            .map_err(|_| SwitchFailure::InvalidChange)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    pub fn apply(
        &self,
        mut stored: StoredSwitches,
        committed_at_ms: i64,
    ) -> Result<(StoredSwitches, ChangeReceipt), SwitchFailure> {
        stored
            .version
            .validate()
            .map_err(|_| SwitchFailure::Malformed)?;
        let command = self.command();
        let next_revision = crate::rules::advance_switch_version(
            stored.version.epoch.as_u128(),
            stored.version.revision.get(),
            command.expected_epoch.as_u128(),
            command.expected_revision.get(),
            SwitchFailure::VersionConflict,
        )?;
        stored.version.revision =
            Revision::new(next_revision).ok_or(SwitchFailure::VersionConflict)?;
        let mut diff: Vec<_> = command
            .set
            .iter()
            .map(|(key, value)| (key, Some(value)))
            .chain(command.reset_keys.iter().map(|&key| (key, None)))
            .map(|(key, after_override)| {
                let transition = crate::rules::switch_entry_transition(
                    key.spec().default,
                    stored.overrides.get(key),
                    after_override,
                );
                match transition.after_override {
                    Some(value) => stored.overrides.insert(key, value),
                    None => stored.overrides.remove(key),
                }
                BooleanDiff {
                    key,
                    before_override: transition.before_override,
                    after_override: transition.after_override,
                    before_effective: transition.before_effective,
                    after_effective: transition.after_effective,
                }
            })
            .collect();
        diff.sort_by_key(|entry| entry.key);
        let receipt = ChangeReceipt {
            id: command.id(),
            version: stored.version.clone(),
            actor: self.actor.clone(),
            committed_at_ms,
            reason_code: command.reason_code,
            issue_number: command.issue_number,
            diff,
        };
        Ok((stored, receipt))
    }
}
