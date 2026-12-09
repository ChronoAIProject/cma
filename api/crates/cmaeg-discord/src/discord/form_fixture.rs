use cmaeg_core::message::OutboundMessage;
use serde_json::{json, Value};

pub(super) fn message() -> OutboundMessage {
    serde_json::from_value(json!({"text":"Complete the request", "blocks":[{"type":"form","id":"private-form","fields":[
        {"id":"private-text","label":"Name","required":true,"kind":{"type":"text"}},
        {"id":"private-choice","label":"Scope","required":false,"kind":{"type":"choice","options":[{"id":"private-read","label":"Read"},{"id":"private-write","label":"Write"}]}},
        {"id":"private-number","label":"Amount","required":true,"kind":{"type":"number"}},
        {"id":"private-date","label":"Date","required":true,"kind":{"type":"date"}}
    ]}]})).unwrap()
}
pub(super) fn values() -> Value {
    json!([
        {"type":18,"component":{"type":4,"custom_id":"f0","value":"Ada"}},
        {"type":18,"component":{"type":3,"custom_id":"f1","values":["1"]}},
        {"type":18,"component":{"type":4,"custom_id":"f2","value":"12.5"}},
        {"type":18,"component":{"type":4,"custom_id":"f3","value":"2028-02-29"}}
    ])
}
