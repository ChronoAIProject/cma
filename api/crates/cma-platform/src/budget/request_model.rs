use serde::{Deserialize, Serialize};
use std::borrow::Cow;

use super::{BudgetError, BudgetPolicy};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_model_spec.rs");

/// Operators certify the admitted text model's byte-token and framing bound.
/// Rates in the owner policy must cover the highest applicable model valuation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestModelPolicy {
    pub model: String,
    pub input_overhead_tokens: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "RequestModelPolicy", deny_unknown_fields)]
struct RequestModelPolicyWire<'a> {
    model: Cow<'a, str>,
    input_overhead_tokens: u64,
}

impl Serialize for RequestModelPolicy {
    // formal: core — Write the proved model spelling and overhead through the existing Serde record. | budget::request_model::request_model_wire_fields
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (model, input_overhead_tokens) = request_model_wire_fields(self);
        RequestModelPolicyWire {
            model: Cow::Borrowed(model),
            input_overhead_tokens,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RequestModelPolicy {
    // formal: core — Rebuild the policy from the original Serde reader's model and overhead. | budget::request_model::request_model_from_wire_fields
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = RequestModelPolicyWire::deserialize(deserializer)?;
        Ok(request_model_from_wire_fields(
            wire.model.into_owned(),
            wire.input_overhead_tokens,
        ))
    }
}

impl RequestModelPolicy {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requested_model_admission_rule(self.model@, self.input_overhead_tokens, result)))]
    pub fn validate(&self) -> Result<(), BudgetError> {
        let model = self.model.as_str();
        let mut chars = model.chars();
        let Some(first) = chars.next() else {
            return Err(BudgetError::InvalidPolicy);
        };
        let last = chars.next_back().unwrap_or(first);
        validate_model(
            model,
            self.input_overhead_tokens,
            !first.is_whitespace() && !last.is_whitespace(),
        )
    }

    // formal: core — Validate the model, resolve the owner policy only on model success, and value only after admission. | budget::request_model::RequestModelPolicy::validate, rules::admitted_budget_quote, budget::request_model::quote_validated
    pub fn quote(&self, policy: &BudgetPolicy, request: &ModelRequest) -> Result<u64, BudgetError> {
        let model = self.validate();
        let owner = match model {
            Ok(()) => Some(policy.validate()),
            Err(_) => None,
        };
        crate::rules::admitted_budget_quote(model, owner)?;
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequest {
    pub model: String,
    pub input_bytes: u64,
    pub max_output_tokens: u64,
    /// Digest only: prompt content and credentials never enter the budget ledger.
    pub fingerprint: String,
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
    super::values::quote_request(
        policy,
        pricing.input_overhead_tokens,
        model == pricing.model.as_str(),
        input_bytes,
        max_output_tokens,
        fingerprint.as_bytes(),
    )
}

#[expect(
    clippy::needless_as_bytes,
    reason = "Verus specifies the UTF-8 byte slice length"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_model_rule(model, overhead, trimmed, result)))]
pub fn validate_model(model: &str, overhead: u64, trimmed: bool) -> Result<(), BudgetError> {
    super::values::validate_request_model_policy(model.as_bytes().len().max(1), trimmed, overhead)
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_model_wire_fields_rule(policy, result)))]
pub fn request_model_wire_fields(policy: &RequestModelPolicy) -> (&str, u64) {
    (policy.model.as_str(), policy.input_overhead_tokens)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_model_from_wire_fields_rule(&model, input_overhead_tokens, &result)))]
pub fn request_model_from_wire_fields(
    model: String,
    input_overhead_tokens: u64,
) -> RequestModelPolicy {
    RequestModelPolicy {
        model,
        input_overhead_tokens,
    }
}
