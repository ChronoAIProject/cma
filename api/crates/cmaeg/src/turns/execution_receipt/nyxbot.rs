use super::{ExecutionReceipt, ExecutionReceiptVerifier, ExecutionScope};
use serde::Deserialize;
use serde_json::Value;

pub(super) const PROVIDER: &str = "nyxbot";

pub(super) struct Verifier;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    response_id: String,
    event_id: String,
    executor_reference: String,
}

impl ExecutionReceiptVerifier for Verifier {
    fn verify(&self, scope: &ExecutionScope, terminal: &Value) -> Option<ExecutionReceipt> {
        // The provider attests to execution in the authenticated response body.
        // Check the receipt's binding before projecting its opaque reference.
        let value = terminal.get("nyxbot_execution_receipt")?;
        let receipt = Receipt::deserialize(value)
            .map_err(|_| tracing::debug!("Ignoring malformed NyxBot execution receipt"))
            .ok()?;
        if scope.provider != PROVIDER
            || terminal["status"] != "completed"
            || receipt.version != 1
            || receipt.response_id != scope.response_id
            || receipt.event_id != scope.event_id
            || !valid_executor_reference(&receipt.executor_reference)
        {
            tracing::debug!("Ignoring unverified NyxBot execution receipt");
            return None;
        }
        Some(ExecutionReceipt {
            scope: scope.clone(),
            reference: receipt.executor_reference,
        })
    }
}

fn valid_executor_reference(value: &str) -> bool {
    value.strip_prefix("nyxexec_").is_some_and(|suffix| {
        suffix.len() == 32
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}
