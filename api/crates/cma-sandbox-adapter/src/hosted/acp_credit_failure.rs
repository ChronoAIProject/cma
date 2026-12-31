//! Translate the managed model gateway's credit refusal at the transport boundary.

use crate::acp_credit_evidence::{
    gateway_credit_body_start, gateway_credit_decoder, gateway_credit_output, gateway_credit_refused, GatewayCreditDecoder,
};

pub use crate::acp_credit_evidence::RECOVERY;

// formal: core — Project the exact envelope and first parsed value into the checked decoder and credit disposition. | acp_credit_evidence::gateway_credit_output
pub fn classify(message: &str, bounded_json: bool) -> Option<(&'static str, &'static str)> {
    // Match the observed transport diagnostic, then parse its structured body.
    // A number or billing phrase in arbitrary model output is not evidence.
    let message = message.trim_start();
    let start = gateway_credit_body_start(message.as_bytes())?;
    // The matched ASCII prefix ends at a UTF-8 boundary.
    let body = message.get(start..)?.trim_start();
    // The transport can append URL/request diagnostics after the JSON object.
    let confirmed = match gateway_credit_decoder(bounded_json) {
        GatewayCreditDecoder::Bounded => Some(super::credit_error_json::matches(body)),
        GatewayCreditDecoder::Legacy => {
            serde_json::Deserializer::from_str(body)
                .into_iter::<serde_json::Value>()
                .next()
                .and_then(Result::ok)
                .map(|error| {
                    gateway_credit_refused(
                        error.get("error").and_then(serde_json::Value::as_str),
                        error.get("error_code").and_then(serde_json::Value::as_u64),
                    )
                })
        }
    };
    gateway_credit_output(confirmed)
}
