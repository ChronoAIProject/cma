//! Gateway delivery for an authorized login continuation.

use super::request_json;
use crate::rules::continuation_delivery::{
    continuation_confirmed_receipt, continuation_delivery_plan, continuation_receipt_fields,
};
use layer2_core::{bots::BotError, profiles::content_digest};
use serde_json::{json, Value};

/// Send the final text to the retained reply target and return the digest of the confirmed receipt.
// formal: blocked — Serialize the prepared POST and digest the original confirmation. | reqwest, serde_json and the retained content codec | continuation_delivery_plan, continuation_receipt_fields and continuation_confirmed_receipt choose the complete request and exact receipt. | bot_setup::continuation_delivery_requires_the_exact_confirmed_receipt
pub async fn deliver_continuation_reply(
    http: &reqwest::Client,
    gateway: &str,
    target: &str,
    credential: &str,
    notification: &str,
    text: &str,
) -> Result<String, BotError> {
    let plan = continuation_delivery_plan(target, notification, text);
    let response = request_json(
        http.post(format!(
            "{gateway}{}{}{}",
            plan.target_prefix, plan.target, plan.target_suffix,
        ))
        .bearer_auth(credential)
        .header(
            plan.idempotency_header,
            format!("{}{}", plan.idempotency_prefix, plan.notification),
        )
        .json(&json!({(plan.text_field): plan.text})),
    )
    .await?;
    let (delivery, outcome) = continuation_receipt_fields();
    let receipt: &Value =
        continuation_confirmed_receipt(response[delivery][outcome].as_str(), &response)
            .ok_or(BotError::Unavailable)?;
    content_digest(receipt).map_err(|_| BotError::Unavailable)
}
