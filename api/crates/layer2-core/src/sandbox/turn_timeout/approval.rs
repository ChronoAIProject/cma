//! Accounting for authenticated, pre-bound approval operations in one turn.
use cma_operation_runner::fenced_timeout::turn_rules::{turn_approval_wait, ApprovalWait};
use cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::{
    approval_budget_exhaustion, approval_episode_deadline, approval_interval_union,
    approval_waiting_since, earliest_approval_limit, ordered_approval_intervals,
    retained_approval_binding_valid, retained_approval_budget_valid, retained_approval_header_valid,
    RetainedApprovalHeader, RetainedApprovalOperation, RetainedApprovalResolution,
    RetainedApprovalRow, RetainedApprovalTiming,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{identifier, TurnTimeoutError};
mod events;

pub const DEFAULT_APPROVAL_BUDGET_MS: i64 = 300_000;
const MAX_OPERATIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalLimits {
    pub episode_ms: i64,
    pub total_ms: i64,
}

impl Default for ApprovalLimits {
    fn default() -> Self {
        Self {
            episode_ms: DEFAULT_APPROVAL_BUDGET_MS,
            total_ms: DEFAULT_APPROVAL_BUDGET_MS,
        }
    }
}

/// Authenticated clock capability, frozen before eligible operations dispatch.
/// The interval maps a provider timestamp into possible service timestamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalClockBounds {
    pub offset_min_ms: i64,
    pub offset_max_ms: i64,
    pub valid_until_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalOperationBinding {
    pub operation_id: String,
    pub model_attempt_id: String,
    pub provider: String,
    pub authority_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingApprovalReceipt {
    pub binding: ApprovalOperationBinding,
    pub review_id: String,
    pub revision: u64,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalResolution {
    Approved,
    Denied,
    Expired,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedApprovalReceipt {
    pub binding: ApprovalOperationBinding,
    pub revision: u64,
    pub resolved_at_ms: i64,
    pub resolution: ApprovalResolution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    binding: ApprovalOperationBinding,
    registered_at_ms: i64,
    revision: u64,
    receipt_sha256: Option<String>,
    review_id: Option<String>,
    started_at_ms: Option<i64>,
    expires_at_ms: Option<i64>,
    ended_at_ms: Option<i64>,
    resolution: Option<ApprovalResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalBudget {
    limits: ApprovalLimits,
    clock: ApprovalClockBounds,
    admitted_at_ms: i64,
    observed_at_ms: i64,
    operations: Vec<Operation>,
}

impl ApprovalBudget {
    pub fn admit(
        limits: ApprovalLimits,
        clock: ApprovalClockBounds,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        let value = Self {
            limits,
            clock,
            admitted_at_ms: now_ms,
            observed_at_ms: now_ms,
            operations: Vec::new(),
        };
        value.validate()?;
        Ok(value)
    }

    // formal: no decision — Project the original bounded policy and each persisted operation into cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::retained_approval_budget_valid.
    pub fn validate(&self) -> Result<(), TurnTimeoutError> {
        let header = RetainedApprovalHeader {
            admitted: self.admitted_at_ms,
            observed: self.observed_at_ms,
            episode_limit: self.limits.episode_ms,
            cumulative_limit: self.limits.total_ms,
            clock_valid_until: self.clock.valid_until_ms,
            offset_min: self.clock.offset_min_ms,
            offset_max: self.clock.offset_max_ms,
            operations: self.operations.len(),
        };
        if !retained_approval_header_valid(&header) {
            return Err(TurnTimeoutError::Invalid);
        }
        let operations: Vec<_> = self.operations.iter().map(|operation| RetainedApprovalOperation {
            attempt: &operation.binding.model_attempt_id,
            provider: &operation.binding.provider,
            authority: &operation.binding.authority_digest,
            row: RetainedApprovalRow {
                operation: &operation.binding.operation_id,
                registered: operation.registered_at_ms,
                revision: operation.revision,
                receipt: operation.receipt_sha256.as_deref(),
                review: operation.review_id.as_deref(),
                started: operation.started_at_ms,
                expires: operation.expires_at_ms,
                ended: operation.ended_at_ms,
                resolution: operation.resolution.map(|resolution| match resolution {
                    ApprovalResolution::Approved => RetainedApprovalResolution::Approved,
                    ApprovalResolution::Denied => RetainedApprovalResolution::Denied,
                    ApprovalResolution::Expired => RetainedApprovalResolution::Expired,
                    ApprovalResolution::Disconnected => RetainedApprovalResolution::Disconnected,
                }),
            },
        }).collect();
        retained_approval_budget_valid(&header, &operations)
            .then_some(())
            .ok_or(TurnTimeoutError::Invalid)
    }

    /// Reserve bounded custody before forwarding. A full budget cannot evict an
    /// old operation to make room for another remote effect.
    pub fn register(
        &self,
        binding: ApprovalOperationBinding,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        validate_binding(&binding)?;
        if let Some(old) = self
            .operations
            .iter()
            .find(|old| old.binding.operation_id == binding.operation_id)
        {
            return if old.binding == binding {
                Ok(self.with_observed_time(now_ms))
            } else {
                Err(TurnTimeoutError::Conflict)
            };
        }
        let now_ms = now_ms.max(self.observed_at_ms);
        if now_ms > self.clock.valid_until_ms
            || self.operations.len() == MAX_OPERATIONS
            || self
                .deadline_at_ms()
                .is_some_and(|deadline| deadline <= now_ms)
        {
            return Err(TurnTimeoutError::Conflict);
        }
        let mut next = self.clone();
        next.observed_at_ms = now_ms;
        next.operations.push(Operation {
            binding,
            registered_at_ms: now_ms,
            revision: 0,
            receipt_sha256: None,
            review_id: None,
            started_at_ms: None,
            expires_at_ms: None,
            ended_at_ms: None,
            resolution: None,
        });
        next.validate()?;
        Ok(next)
    }

    pub fn pending(
        &self,
        receipt: &PendingApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let index = self.operation(&receipt.binding)?;
        let old = &self.operations[index];
        let fingerprint = fingerprint(receipt)?;
        if receipt.revision == old.revision && old.receipt_sha256.as_ref() == Some(&fingerprint) {
            return Ok(self.with_observed_time(now_ms));
        }
        if receipt.revision == 0
            || receipt.revision <= old.revision
            || old.resolution.is_some()
            || !identifier(&receipt.review_id, 256)
            || receipt.expires_at_ms < receipt.created_at_ms
        {
            return Err(TurnTimeoutError::Conflict);
        }
        let now_ms = now_ms.max(self.observed_at_ms);
        self.require_clock(now_ms)?;
        let start = receipt
            .created_at_ms
            .checked_add(self.clock.offset_min_ms)
            .ok_or(TurnTimeoutError::Invalid)?;
        let latest_start = receipt
            .created_at_ms
            .checked_add(self.clock.offset_max_ms)
            .ok_or(TurnTimeoutError::Invalid)?;
        let expiry = receipt
            .expires_at_ms
            .checked_add(self.clock.offset_min_ms)
            .ok_or(TurnTimeoutError::Invalid)?;
        if start > now_ms || latest_start < old.registered_at_ms || expiry < old.registered_at_ms {
            return Err(TurnTimeoutError::Conflict);
        }
        let mut next = self.clone();
        next.observed_at_ms = now_ms;
        let operation = &mut next.operations[index];
        operation.revision = receipt.revision;
        operation.receipt_sha256 = Some(fingerprint);
        operation.review_id = Some(receipt.review_id.clone());
        // A replacement review can shorten the episode, never restart it.
        operation.started_at_ms = Some(
            old.started_at_ms
                .map_or(start, |previous| previous.min(start))
                .max(old.registered_at_ms),
        );
        operation.expires_at_ms = Some(
            old.expires_at_ms
                .map_or(expiry, |previous| previous.min(expiry)),
        );
        next.validate()?;
        Ok(next)
    }

    pub fn resolve(
        &self,
        receipt: &ResolvedApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let index = self.operation(&receipt.binding)?;
        let old = &self.operations[index];
        let fingerprint = fingerprint(receipt)?;
        if receipt.revision == old.revision && old.receipt_sha256.as_ref() == Some(&fingerprint) {
            return Ok(self.with_observed_time(now_ms));
        }
        if receipt.revision <= old.revision || old.resolution.is_some() {
            return Err(TurnTimeoutError::Conflict);
        }
        let start = old.started_at_ms.ok_or(TurnTimeoutError::Conflict)?;
        let now_ms = now_ms.max(self.observed_at_ms);
        self.require_clock(now_ms)?;
        let earliest_end = receipt
            .resolved_at_ms
            .checked_add(self.clock.offset_min_ms)
            .ok_or(TurnTimeoutError::Invalid)?;
        let end = receipt
            .resolved_at_ms
            .checked_add(self.clock.offset_max_ms)
            .ok_or(TurnTimeoutError::Invalid)?
            .min(now_ms);
        if earliest_end > now_ms || end < start {
            return Err(TurnTimeoutError::Conflict);
        }
        if receipt.resolution == ApprovalResolution::Approved && end > old.expires_at_ms.unwrap() {
            return Err(TurnTimeoutError::Conflict);
        }
        let mut next = self.clone();
        next.observed_at_ms = now_ms;
        let operation = &mut next.operations[index];
        operation.revision = receipt.revision;
        operation.receipt_sha256 = Some(fingerprint);
        operation.ended_at_ms = Some(end);
        operation.resolution = Some(receipt.resolution);
        next.validate()?;
        Ok(next)
    }

    // formal: open — Forward every retained approval to the wait predicate with an open disposition. | cma_operation_runner::fenced_timeout::turn_rules::turn_approval_wait
    pub fn is_waiting(&self) -> bool {
        self.waiting_on_turn(true)
    }

    // formal: open — Observe each original approval start and resolution in stored order. An empty projection for a closed turn preserves the exact predicate. | cma_operation_runner::fenced_timeout::turn_rules::turn_approval_wait
    fn waiting_on_turn(&self, open: bool) -> bool {
        if !open {
            return turn_approval_wait(open, &[]);
        }
        turn_approval_wait(open, &self.waiting_rows())
    }

    // formal: no decision — Project the original start time and resolution presence in stored order.
    fn waiting_rows(&self) -> Vec<ApprovalWait> {
        self.operations
            .iter()
            .map(|operation| ApprovalWait {
                started_at_ms: operation.started_at_ms,
                resolved: operation.resolution.is_some(),
            })
            .collect()
    }

    pub(super) fn has_operations(&self) -> bool {
        !self.operations.is_empty()
    }

    // formal: no decision — Fold the original approval times via cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::approval_waiting_since.
    pub fn waiting_since_ms(&self) -> Option<i64> {
        approval_waiting_since(&self.timing_rows())
    }

    // formal: no decision — Fold original episode and budget minima using cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::{approval_episode_deadline, earliest_approval_limit}.
    pub fn deadline_at_ms(&self) -> Option<i64> {
        let episodes = approval_episode_deadline(&self.timing_rows(), self.limits.episode_ms)
            .expect("started approval has an expiry");
        earliest_approval_limit(episodes, self.budget_exhaustion_at())
    }

    pub fn consumed_ms(&self, now_ms: i64) -> i64 {
        let now_ms = now_ms.max(self.observed_at_ms);
        self.intervals()
            .into_iter()
            .map(|(start, end)| end.min(now_ms).saturating_sub(start).max(0))
            .fold(0, i64::saturating_add)
    }

    // formal: no decision — Charge the original merged intervals via cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::approval_budget_exhaustion after ordered episode validation.
    fn budget_exhaustion_at(&self) -> Option<i64> {
        approval_budget_exhaustion(&self.intervals(), self.limits.total_ms)
    }

    // formal: no decision — Preserve order and interval union via cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::{ordered_approval_intervals, approval_interval_union}.
    fn intervals(&self) -> Vec<(i64, i64)> {
        approval_interval_union(&ordered_approval_intervals(&self.timing_rows()))
    }

    // formal: no decision — Borrow each original approval timestamp and resolution bit in order.
    fn timing_rows(&self) -> Vec<RetainedApprovalTiming> {
        self.operations.iter().map(|operation| RetainedApprovalTiming {
            started: operation.started_at_ms,
            expires: operation.expires_at_ms,
            ended: operation.ended_at_ms,
            resolved: operation.resolution.is_some(),
        }).collect()
    }

    fn operation(&self, binding: &ApprovalOperationBinding) -> Result<usize, TurnTimeoutError> {
        self.operations
            .iter()
            .position(|operation| &operation.binding == binding)
            .ok_or(TurnTimeoutError::Conflict)
    }

    fn require_clock(&self, now_ms: i64) -> Result<(), TurnTimeoutError> {
        if now_ms > self.clock.valid_until_ms {
            return Err(TurnTimeoutError::Conflict);
        }
        Ok(())
    }

    fn with_observed_time(&self, now_ms: i64) -> Self {
        let mut next = self.clone();
        next.observed_at_ms = now_ms.max(self.observed_at_ms);
        next
    }
}

// formal: no decision — Qualify exact approval identity fields via cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::retained_approval_binding_valid.
fn validate_binding(binding: &ApprovalOperationBinding) -> Result<(), TurnTimeoutError> {
    retained_approval_binding_valid(
        &binding.operation_id,
        &binding.model_attempt_id,
        &binding.provider,
        &binding.authority_digest,
    )
    .then_some(())
    .ok_or(TurnTimeoutError::Invalid)
}

fn fingerprint(value: &impl Serialize) -> Result<String, TurnTimeoutError> {
    serde_json::to_vec(value)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|_| TurnTimeoutError::Invalid)
}

#[cfg(test)]
mod tests;
