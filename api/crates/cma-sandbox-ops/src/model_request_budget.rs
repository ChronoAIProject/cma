use std::sync::Arc;

use layer2_core::budget::{
    BudgetError, ModelRequest, RequestBudget, RequestHold, RequestScope, RequestUsage,
};
use sha2::{Digest, Sha256};

use crate::rules::{reserve_request_terms, settlement_plan, SettlementPlan};

#[derive(Clone)]
pub struct RequestBudgetContext {
    pub budget: Arc<dyn RequestBudget>,
    pub scope: RequestScope,
}

pub struct RequestPermit {
    budget: Arc<dyn RequestBudget>,
    hold: RequestHold,
}

impl RequestBudgetContext {
    // formal: core — Serde JSON projection, SHA-256 and async budget store apply the exact request terms | rules::reserve_request_terms
    pub async fn reserve(&self, body: &[u8]) -> Result<Option<RequestPermit>, BudgetError> {
        let envelope: serde_json::Value =
            serde_json::from_slice(body).map_err(|_| BudgetError::Unavailable)?;
        let (model, input_bytes, max_output_tokens) = reserve_request_terms(
            envelope["model"].as_str(),
            envelope["max_output_tokens"].as_u64(),
            body.len(),
        )
        .ok_or(BudgetError::Unavailable)?;
        let request = ModelRequest {
            model: model.into(),
            input_bytes,
            max_output_tokens,
            fingerprint: format!("{:x}", Sha256::digest(body)),
        };
        self.budget
            .reserve_request(&self.scope, &request)
            .await
            .map(|hold| {
                hold.map(|hold| RequestPermit {
                    budget: self.budget.clone(),
                    hold,
                })
            })
    }
}

impl RequestPermit {
    // formal: core — Serde JSON projection and async budget store apply the proved full-usage settlement plan, then return the bound error | rules::settlement_plan
    pub async fn settle(&self, body: &[u8]) -> Result<(), BudgetError> {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
            return Ok(());
        };
        let SettlementPlan::Settle {
            input: input_tokens,
            output: output_tokens,
            over_limit,
        } = settlement_plan(
            value["status"].as_str(),
            value["error"].is_null(),
            value["model"].as_str(),
            &self.hold.request.model,
            value["usage"]["input_tokens"].as_u64(),
            value["usage"]["output_tokens"].as_u64(),
            self.hold.input_tokens_bound,
            self.hold.request.max_output_tokens,
        )
        else {
            return Ok(());
        };
        self.budget
            .settle_request(
                &self.hold,
                RequestUsage {
                    input_tokens,
                    output_tokens,
                },
            )
            .await?;
        if over_limit {
            return Err(BudgetError::Unavailable);
        }
        Ok(())
    }
}
