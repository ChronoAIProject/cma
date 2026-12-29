use serde::{Deserialize, Serialize};

use super::{BudgetError, BudgetPolicy};

/// Operators certify the admitted text model's byte-token and framing bound.
/// Rates in the owner policy must cover the highest applicable model valuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestModelPolicy {
    pub model: String,
    pub input_overhead_tokens: u64,
}

impl RequestModelPolicy {
    // Open proof — Bind Rust Unicode trimming and the model byte length to the policy facts.
    pub fn validate(&self) -> Result<(), BudgetError> {
        let trimmed = self.model.trim();
        super::values::validate_request_model_policy(
            self.model.len(),
            trimmed == self.model,
            self.input_overhead_tokens,
        )
    }

    pub fn quote(&self, policy: &BudgetPolicy, request: &ModelRequest) -> Result<u64, BudgetError> {
        self.validate()?;
        policy.validate()?;
        super::quote_request(
            policy,
            self.input_overhead_tokens,
            request.model == self.model,
            request.input_bytes,
            request.max_output_tokens,
            request.fingerprint.as_bytes(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequest {
    pub model: String,
    pub input_bytes: u64,
    pub max_output_tokens: u64,
    /// Digest only: prompt content and credentials never enter the budget ledger.
    pub fingerprint: String,
}
