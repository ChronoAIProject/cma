//! Custom sinks preserve neutral messages as JSON without platform degradation.
use cmaeg_core::{
    message::{
        BlockRendering, BlockRenderingOutcome, OutboundMessage, RenderingOutcome, RenderingReport,
    },
    seal::EventRefPayload,
};
use cmaeg_delivery::custom as pure;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub fn report(message: &OutboundMessage) -> RenderingReport {
    RenderingReport {
        outcome: RenderingOutcome::Rendered,
        blocks: message
            .blocks
            .iter()
            .enumerate()
            .map(|(index, _)| BlockRendering {
                index: index as u16,
                outcome: BlockRenderingOutcome::Exact,
            })
            .collect(),
    }
}
pub fn result(public_origin: &str, event: &EventRefPayload, kind: &str, data: Value) -> Value {
    let channel = format!("{:x}", Sha256::digest(event.channel_id.as_str().as_bytes()));
    json!({"specversion":"1.0","type":kind,"source":format!("{public_origin}/channels/{}", &channel[..16]),
        "id":uuid::Uuid::new_v4().to_string(), "subject":event.event_id,
        "time":time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap(),
        "datacontenttype":"application/json", "data":data })
}
pub fn data(
    event: &EventRefPayload,
    text: Option<&str>,
    message: Option<&OutboundMessage>,
    error: Option<cmaeg_core::problem::Problem>,
) -> Value {
    pure::data(
        identity(event),
        text,
        message.map(|value| serde_json::to_value(value).expect("message serializes")),
        error.map(|value| serde_json::to_value(value).expect("problem serializes")),
    )
}

pub(in crate::delivery) fn identity(event: &EventRefPayload) -> pure::EventIdentity<'_> {
    pure::EventIdentity {
        event_id: event.event_id.as_str(),
        conversation_id: event.conversation_id.as_str(),
    }
}
