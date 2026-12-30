//! Request holds are separate from customer billing and never authorize replay.

use serde::{Deserialize, Serialize};

use super::{BudgetError, BudgetPolicy};
use cma_types::AgentId;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_spec.rs");

/// Operators certify the admitted text model's byte-token and framing bound.
/// Rates in the owner policy must cover the highest applicable model valuation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RequestModelPolicy {
    pub model: String,
    pub input_overhead_tokens: u64,
}

impl RequestModelPolicy {
    // formal: core — Project Unicode trimming into the verified model bounds. | budget::request::validate_model
    pub fn validate(&self) -> Result<(), BudgetError> {
        let trimmed = self.model.trim();
        validate_model(
            self.model.as_str(),
            self.input_overhead_tokens,
            !trimmed.is_empty() && trimmed == self.model,
        )
    }

    // formal: core — Validate the request model and Jiff timezone before quoting the certified bound. | budget::request::quote_validated
    pub fn quote(&self, policy: &BudgetPolicy, request: &ModelRequest) -> Result<u64, BudgetError> {
        self.validate()?;
        policy.validate()?;
        quote_validated(
            self,
            policy,
            request.model.as_str(),
            request.input_bytes,
            request.max_output_tokens,
            request.fingerprint.as_str(),
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_quote_rule(pricing, policy, model, input_bytes, max_output_tokens, fingerprint, result)))]
pub fn quote_validated(
    pricing: &RequestModelPolicy,
    policy: &BudgetPolicy,
    model: &str,
    input_bytes: u64,
    max_output_tokens: u64,
    fingerprint: &str,
) -> Result<u64, BudgetError> {
    if model != pricing.model.as_str()
        || input_bytes == 0
        || input_bytes > 32 * 1024
        || max_output_tokens == 0
        || max_output_tokens > 4096
        || !valid_fingerprint(fingerprint.as_bytes())
    {
        return Err(BudgetError::Unavailable);
    }
    let input = input_bytes
        .checked_add(pricing.input_overhead_tokens)
        .ok_or(BudgetError::Unavailable)?;
    policy.value_usage(input, max_output_tokens)
}

#[expect(
    clippy::needless_as_bytes,
    reason = "Verus specifies the UTF-8 byte slice length"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_model_rule(model, overhead, trimmed, result)))]
pub fn validate_model(model: &str, overhead: u64, trimmed: bool) -> Result<(), BudgetError> {
    if !trimmed || model.as_bytes().len() > 128 || overhead == 0 || overhead > 1_048_576 {
        return Err(BudgetError::InvalidPolicy);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fingerprint_rule(bytes@, result)))]
pub fn valid_fingerprint(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == 64,
            forall|i: int| 0 <= i < index ==> hexadecimal(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        index += 1;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RequestScope {
    pub agent_id: AgentId,
    pub turn_sequence: u64,
    pub request_id: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ModelRequest {
    pub model: String,
    pub input_bytes: u64,
    pub max_output_tokens: u64,
    /// Digest only: prompt content and credentials never enter the budget ledger.
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RequestHold {
    pub scope: RequestScope,
    pub request: ModelRequest,
    pub input_tokens_bound: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[async_trait::async_trait]
pub trait RequestBudget: Send + Sync {
    /// Only a fresh, confirmed commit permits one send. A repeated key must not
    /// return another send permit, including after an uncertain prior outcome.
    /// None means a confirmed read found this owner outside the enabled scope.
    async fn reserve_request(
        &self,
        scope: &RequestScope,
        request: &ModelRequest,
    ) -> Result<Option<RequestHold>, BudgetError>;

    /// Missing/ambiguous usage leaves the full hold outstanding. Exact duplicate
    /// settlement is idempotent; conflicting settlement fails closed.
    async fn settle_request(
        &self,
        hold: &RequestHold,
        usage: RequestUsage,
    ) -> Result<(), BudgetError>;
}
