//! Accounting for authenticated, pre-bound approval operations in one turn.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::approval_checks::valid_approval_binding;
use super::state::ApprovalWindow;
use super::TurnTimeoutError;
pub mod event_rules;
mod events;
pub mod resolution;
pub mod waits;

pub use resolution::ApprovalResolution;
pub use waits::ApprovalOperationBinding;
use waits::{
    approval_budget_valid, approval_deadline_ms, bound_operation, budget_exhaustion_ms,
    consumed_wait_ms, has_open_wait, later, open_wait_since, pending_effect, registered_operation,
    registration, resolution_effect, with_recorded_resolution, with_recorded_wait,
    ApprovalOperation, BudgetClock, PendingEffect, PendingReceipt, Registration, ResolutionEffect,
    ResolutionReceipt,
};

pub const DEFAULT_APPROVAL_BUDGET_MS: i64 = 300_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalLimits {
    pub episode_ms: i64,
    pub total_ms: i64,
}

impl Default for ApprovalLimits {
    // formal: no decision — Allow five minutes for one wait and for all waits of a turn.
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
pub struct PendingApprovalReceipt {
    pub binding: ApprovalOperationBinding,
    pub review_id: String,
    pub revision: u64,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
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
pub struct ApprovalBudget {
    limits: ApprovalLimits,
    clock: ApprovalClockBounds,
    admitted_at_ms: i64,
    observed_at_ms: i64,
    operations: Vec<ApprovalOperation>,
}

impl ApprovalBudget {
    // formal: core — Start an empty budget and check it. | turn_timeout::approval::waits::approval_budget_valid
    pub fn admit_budget(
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

    // formal: core — Check the limits, the clock and every retained operation. | turn_timeout::approval::waits::approval_budget_valid
    pub fn validate(&self) -> Result<(), TurnTimeoutError> {
        if !approval_budget_valid(self.budget_clock(), &self.operations) {
            return Err(TurnTimeoutError::Invalid);
        }
        Ok(())
    }

    // formal: no decision — Copy the limits, the clock range and the observed times.
    fn budget_clock(&self) -> BudgetClock {
        BudgetClock {
            episode_ms: self.limits.episode_ms,
            total_ms: self.limits.total_ms,
            offset_min_ms: self.clock.offset_min_ms,
            offset_max_ms: self.clock.offset_max_ms,
            valid_until_ms: self.clock.valid_until_ms,
            admitted_at_ms: self.admitted_at_ms,
            observed_at_ms: self.observed_at_ms,
        }
    }

    /// Reserve bounded custody before forwarding. A full budget cannot evict an
    /// old operation to make room for another remote effect.
    // formal: core — Check the budget and the binding, then replay, refuse or append as the rule decides. | turn_timeout::approval::waits::registration
    pub fn register(
        &self,
        binding: ApprovalOperationBinding,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        validate_binding(&binding)?;
        let deadline = self.deadline_at_ms();
        match registration(
            &self.operations,
            &binding,
            self.budget_clock(),
            deadline,
            now_ms,
        ) {
            Registration::Replay => Ok(self.with_observed_time(now_ms)),
            Registration::Refuse => Err(TurnTimeoutError::Conflict),
            Registration::Append { registered_at_ms } => {
                let mut next = self.clone();
                next.observed_at_ms = registered_at_ms;
                next.operations
                    .push(registered_operation(binding, registered_at_ms));
                next.validate()?;
                Ok(next)
            }
        }
    }

    // formal: core — Give the bound operation and the receipt to the rule, write the wait it returns and check the budget. | turn_timeout::approval::waits::pending_effect
    pub fn pending(
        &self,
        receipt: &PendingApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let index = bound_operation(&self.operations, &receipt.binding)?;
        let sha256 = fingerprint(receipt)?;
        let facts = PendingReceipt {
            revision: receipt.revision,
            review_id: &receipt.review_id,
            created_at_ms: receipt.created_at_ms,
            expires_at_ms: receipt.expires_at_ms,
            sha256: &sha256,
        };
        match pending_effect(&self.operations[index], facts, self.budget_clock(), now_ms)? {
            PendingEffect::Replay => Ok(self.with_observed_time(now_ms)),
            PendingEffect::Record {
                observed_at_ms,
                started_at_ms,
                expires_at_ms,
            } => {
                let mut next = self.clone();
                next.observed_at_ms = observed_at_ms;
                next.operations[index] = with_recorded_wait(
                    self.operations[index].clone(),
                    receipt.revision,
                    sha256,
                    receipt.review_id.clone(),
                    started_at_ms,
                    expires_at_ms,
                );
                next.validate()?;
                Ok(next)
            }
        }
    }

    // formal: core — Give the bound operation and the receipt to the rule, write the end it returns and check the budget. | turn_timeout::approval::waits::resolution_effect
    pub fn resolve(
        &self,
        receipt: &ResolvedApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let index = bound_operation(&self.operations, &receipt.binding)?;
        let sha256 = fingerprint(receipt)?;
        let facts = ResolutionReceipt {
            revision: receipt.revision,
            resolved_at_ms: receipt.resolved_at_ms,
            resolution: receipt.resolution,
            sha256: &sha256,
        };
        match resolution_effect(&self.operations[index], facts, self.budget_clock(), now_ms)? {
            ResolutionEffect::Replay => Ok(self.with_observed_time(now_ms)),
            ResolutionEffect::Record {
                observed_at_ms,
                ended_at_ms,
            } => {
                let mut next = self.clone();
                next.observed_at_ms = observed_at_ms;
                next.operations[index] = with_recorded_resolution(
                    self.operations[index].clone(),
                    receipt.revision,
                    sha256,
                    ended_at_ms,
                    receipt.resolution,
                );
                next.validate()?;
                Ok(next)
            }
        }
    }

    // formal: core — Look for an open wait among the retained operations. | turn_timeout::approval::waits::has_open_wait
    pub fn is_waiting(&self) -> bool {
        has_open_wait(&self.operations)
    }

    // formal: no decision — Count the retained operations.
    pub(super) fn operation_count(&self) -> usize {
        self.operations.len()
    }

    // formal: core — Read the open wait and the deadline together. | turn_timeout::approval::waits::approval_deadline_ms
    pub(super) fn window(&self) -> ApprovalWindow {
        ApprovalWindow {
            since_ms: self.waiting_since_ms(),
            deadline_ms: self.deadline_at_ms(),
        }
    }

    // formal: core — Find the earliest open wait among the retained operations. | turn_timeout::approval::waits::open_wait_since
    pub fn waiting_since_ms(&self) -> Option<i64> {
        open_wait_since(&self.operations)
    }

    // formal: core — Give the operations, the episode limit and the exhausted budget to the rule. | turn_timeout::approval::waits::approval_deadline_ms
    pub fn deadline_at_ms(&self) -> Option<i64> {
        approval_deadline_ms(
            &self.operations,
            self.limits.episode_ms,
            self.budget_exhaustion_at(),
        )
    }

    // formal: core — Count the waited time of the retained operations. | turn_timeout::approval::waits::consumed_wait_ms
    pub fn consumed_ms(&self, now_ms: i64) -> i64 {
        consumed_wait_ms(&self.operations, self.observed_at_ms, now_ms)
    }

    // formal: core — Find when the retained waits use up the total budget. | turn_timeout::approval::waits::budget_exhaustion_ms
    fn budget_exhaustion_at(&self) -> Option<i64> {
        budget_exhaustion_ms(&self.operations, self.limits.total_ms)
    }

    // formal: core — Keep the budget and move only its observed time, never back. | turn_timeout::approval::waits::later
    fn with_observed_time(&self, now_ms: i64) -> Self {
        let mut next = self.clone();
        next.observed_at_ms = later(now_ms, self.observed_at_ms);
        next
    }
}

// formal: core — Check all four original binding fields. | turn_timeout::approval_checks::valid_approval_binding
fn validate_binding(binding: &ApprovalOperationBinding) -> Result<(), TurnTimeoutError> {
    if !valid_approval_binding(
        &binding.operation_id,
        &binding.model_attempt_id,
        &binding.provider,
        &binding.authority_digest,
    ) {
        return Err(TurnTimeoutError::Invalid);
    }
    Ok(())
}

// formal: blocked — Name a receipt or an identity by the SHA-256 of its JSON form. | serde_json and sha2 | The digest takes no decision. Every field of the given value goes into it. | turn_timeout::receipt_and_public_ids_match_literal_digests
fn fingerprint(value: &impl Serialize) -> Result<String, TurnTimeoutError> {
    serde_json::to_vec(value)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|_| TurnTimeoutError::Invalid)
}

#[cfg(test)]
mod tests;
