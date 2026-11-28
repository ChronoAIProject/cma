use super::{ExecutionCommandBinding, ExecutionReceipt, ExecutionReceiptVerifier, ExecutionScope};
use serde::Deserialize;
use serde_json::Value;

pub(super) const PROVIDER: &str = "nyxbot";

pub(super) struct Verifier;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    command_binding: ExecutionCommandBinding,
    response_id: String,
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
        if terminal["status"] != "completed"
            || receipt.command_binding.version != 1
            || receipt.command_binding.provider != PROVIDER
            || !valid_executor_reference(&receipt.executor_reference)
        {
            tracing::debug!("Ignoring unverified NyxBot execution receipt");
            return None;
        }
        let binding = receipt.command_binding;
        let proven = ExecutionScope {
            provider: binding.provider,
            channel_record_id: binding.channel_record_id,
            event_id: binding.event_id,
            consumer_id: binding.consumer_id,
            response_id: receipt.response_id,
            command_id: Some(binding.command_id),
        };
        if proven != *scope {
            tracing::debug!("Ignoring NyxBot execution receipt for a different command");
            return None;
        }
        Some(ExecutionReceipt {
            scope: proven,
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
