//! Confirm exact native message and reaction response identities.
use cmaeg_core::{
    channel::lark_resources::safe_id,
    seal::native_lark_effect::{NativeLarkEffectAuthority, NativeLarkEffectTarget},
};
use serde_json::Value;

pub fn exact_message(row: &Value, a: &NativeLarkEffectAuthority, editing: bool) -> bool {
    let sender = &row["sender"];
    let (kind, id_type, id) = match &a.target {
        NativeLarkEffectTarget::Confirmed { .. } => ("app", "app_id", &a.reply.identity.app_id),
        NativeLarkEffectTarget::Received { sender_id } => ("user", "open_id", sender_id),
    };
    let thread = match row.get("thread_id") {
        None => None,
        Some(Value::String(s)) => (!s.is_empty()).then_some(s.as_str()),
        _ => return false,
    };
    row["message_id"].as_str() == Some(&a.reply.message_id)
        && row["chat_id"].as_str() == Some(&a.reply.chat_id)
        && thread == a.reply.thread_id.as_deref()
        && row["deleted"] == false
        && sender["sender_type"].as_str() == Some(kind)
        && sender["id_type"].as_str() == Some(id_type)
        && sender["id"].as_str() == Some(id)
        && sender["tenant_key"].as_str() == Some(&a.reply.identity.tenant_key)
        && if editing {
            matches!(row["msg_type"].as_str(), Some("text" | "post"))
        } else {
            matches!(
                row["msg_type"].as_str(),
                Some("text" | "post" | "image" | "file" | "audio" | "media")
            )
        }
}
pub fn reaction_id<'a>(
    value: &'a Value,
    a: &NativeLarkEffectAuthority,
    emoji: &str,
) -> Option<&'a str> {
    let data = &value["data"];
    let id = data["reaction_id"].as_str()?;
    (safe_id(id, 512)
        && data.pointer("/operator/operator_type")?.as_str()? == "app"
        && data.pointer("/operator/operator_id")?.as_str()? == a.reply.identity.app_id
        && data.pointer("/reaction_type/emoji_type")?.as_str()? == emoji)
        .then_some(id)
}

#[cfg(test)]
#[path = "effect_receipts_tests.rs"]
mod tests;
