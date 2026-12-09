use cmaeg_core::message::OutboundMessage;
use serde_json::json;

pub(super) fn message() -> OutboundMessage {
    serde_json::from_value(json!({"text":"Please answer", "blocks":[{"type":"form","id":"survey","fields":[
        {"id":"business/name","label":"Name","required":true,"kind":{"type":"text"}},
        {"id":"amount","label":"Amount","required":true,"kind":{"type":"number"}},
        {"id":"when","label":"Date","required":true,"kind":{"type":"date"}},
        {"id":"choice","label":"Choose","required":false,"kind":{"type":"choice","options":[{"id":"yes","label":"Yes","selected":true},{"id":"no","label":"No"}]}}
    ]}]})).unwrap()
}
pub(super) fn values() -> super::values::Submitted {
    serde_json::from_value(json!({"f0":"Ada","f1":"-2.5e2","f2":"2028-02-29","f3":"0"})).unwrap()
}
