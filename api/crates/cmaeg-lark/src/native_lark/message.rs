//! Authenticated native message facts and stable identity; no admission or transport.
use cmaeg_core::{
    channel::{native_lark::safe_id, NativeLarkIdentity, NativeLarkSource},
    ids::EventId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Message {
    Text {
        #[serde(skip)]
        quoted_message: Option<cmaeg_core::activity::QuotedMessage>,
        message_id: String,
        chat_id: String,
        sender: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        resources: Vec<super::content::Resource>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        received_sticker: Option<super::stickers::ReceivedSticker>,
        group: bool,
        thread_id: Option<String>,
        mentioned: bool,
        created_ms: i64,
    },
    Recall {
        event_id: String,
        message_id: String,
        chat_id: String,
        role: String,
        occurred_ms: i64,
    },
    Reaction {
        event_id: String,
        message_id: String,
        sender: String,
        emoji: String,
        added: bool,
        occurred_ms: i64,
    },
}
fn id(value: &Value, prefix: &str) -> Result<String, ()> {
    value
        .as_str()
        .filter(|s| safe_id(s) && s.starts_with(prefix))
        .map(str::to_owned)
        .ok_or(())
}
fn millis(value: &Value, now: i64) -> Result<i64, ()> {
    let s = value.as_str().ok_or(())?;
    let v = s.parse::<i64>().map_err(|_| ())?;
    if v.to_string() != s || v <= 0 || v / 1000 > now + 300 || v / 1000 <= now - 7 * 86400 {
        return Err(());
    }
    Ok(v)
}
#[expect(
    clippy::result_unit_err,
    reason = "Preserve the existing parsing error contract across the crate extraction."
)]
pub fn extract(
    source: &NativeLarkSource,
    raw: &Value,
    now: i64,
    quoted_message: Option<cmaeg_core::activity::QuotedMessage>,
) -> Result<Option<Message>, ()> {
    let header = &raw["header"];
    let event = &raw["event"];
    let event_id = id(&header["event_id"], "")?;
    let result = match header["event_type"].as_str() {
        Some("im.message.receive_v1") => {
            let m = &event["message"];
            let sender = &event["sender"];
            if sender["sender_type"] != "user" {
                return Ok(None);
            }
            // A cross-tenant sender is outside this initial single-tenant source.
            if sender["tenant_key"].as_str() != Some(&source.identity.tenant_key) {
                return Err(());
            }
            let chat_id = id(&m["chat_id"], "oc_")?;
            let message_id = id(&m["message_id"], "om_")?;
            let sender = id(&sender["sender_id"]["open_id"], "ou_")?;
            if sender == source.identity.bot_open_id {
                return Ok(None);
            }
            let group = match m["chat_type"].as_str() {
                Some("p2p") => false,
                Some("group") => true,
                _ => return Ok(None),
            };
            let thread_id = match m
                .get("thread_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                Some(s) => Some(id(&Value::String(s.into()), "omt_")?),
                None => None,
            };
            if !group && thread_id.is_some() {
                return Err(());
            }
            let content: Value = serde_json::from_str(
                m["content"]
                    .as_str()
                    .filter(|s| s.len() <= 48 * 1024)
                    .ok_or(())?,
            )
            .map_err(|_| ())?;
            let message_type = m["message_type"].as_str().ok_or(())?;
            let received_sticker = if message_type == "sticker" {
                Some(super::stickers::ReceivedSticker::parse(&content)?)
            } else {
                None
            };
            let (text, resources) = if received_sticker.is_some() {
                (super::stickers::DESCRIPTION.into(), Vec::new())
            } else {
                let Some(parsed) = super::content::parse(message_type, &content)? else {
                    return Ok(None);
                };
                parsed
            };
            let mentions = match m.get("mentions") {
                Some(v) => v
                    .as_array()
                    .filter(|v| v.len() <= 128)
                    .ok_or(())?
                    .as_slice(),
                None => &[],
            };
            let mentioned = mentions.iter().any(|v| {
                v["id"]["open_id"].as_str() == Some(&source.identity.bot_open_id)
                    && v["tenant_key"].as_str() == Some(&source.identity.tenant_key)
                    && v["key"]
                        .as_str()
                        .is_some_and(|k| !k.is_empty() && text.contains(k))
            });
            Message::Text {
                quoted_message,
                message_id,
                chat_id,
                sender,
                text,
                resources,
                received_sticker,
                group,
                thread_id,
                mentioned,
                created_ms: millis(&m["create_time"], now)?,
            }
        }
        Some("im.message.recalled_v1") => {
            let role = event["recall_type"]
                .as_str()
                .filter(|s| {
                    matches!(
                        *s,
                        "message_owner" | "group_owner" | "group_manager" | "enterprise_manager"
                    )
                })
                .ok_or(())?
                .to_owned();
            Message::Recall {
                event_id,
                message_id: id(&event["message_id"], "om_")?,
                chat_id: id(&event["chat_id"], "oc_")?,
                role,
                occurred_ms: millis(&event["recall_time"], now)?,
            }
        }
        Some(kind @ ("im.message.reaction.created_v1" | "im.message.reaction.deleted_v1")) => {
            if event["operator_type"] != "user" {
                return Ok(None);
            }
            let sender = id(&event["user_id"]["open_id"], "ou_")?;
            if sender == source.identity.bot_open_id {
                return Ok(None);
            }
            let emoji = id(&event["reaction_type"]["emoji_type"], "")?;
            Message::Reaction {
                event_id,
                message_id: id(&event["message_id"], "om_")?,
                sender,
                emoji,
                added: kind.ends_with("created_v1"),
                occurred_ms: millis(&event["action_time"], now)?,
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}
impl Message {
    pub fn message_id(&self) -> &str {
        match self {
            Self::Text { message_id, .. }
            | Self::Recall { message_id, .. }
            | Self::Reaction { message_id, .. } => message_id,
        }
    }
    pub fn occurred_ms(&self) -> i64 {
        match self {
            Self::Text { created_ms, .. } => *created_ms,
            Self::Recall { occurred_ms, .. } | Self::Reaction { occurred_ms, .. } => *occurred_ms,
        }
    }
    pub fn has_sticker(&self) -> bool {
        matches!(
            self,
            Self::Text {
                received_sticker: Some(_),
                ..
            }
        )
    }
    pub fn has_resources(&self) -> bool {
        matches!(self, Self::Text { resources, .. } if !resources.is_empty())
    }
    pub fn ordinary(&self) -> bool {
        matches!(self, Self::Text { .. })
    }
    #[expect(
        clippy::result_unit_err,
        reason = "Preserve the existing parsing error contract across the crate extraction."
    )]
    pub fn event_id(&self, identity: &NativeLarkIdentity) -> Result<EventId, ()> {
        let key = match self {
            Self::Text { message_id, .. } => return original_id(identity, message_id),
            Self::Recall { event_id, .. } | Self::Reaction { event_id, .. } => event_id,
        };
        digest_id("event", identity, key)
    }
}
fn digest_id(kind: &str, identity: &NativeLarkIdentity, id: &str) -> Result<EventId, ()> {
    let bytes = serde_json::to_vec(&(kind, identity, id)).map_err(|_| ())?;
    EventId::new(format!("native-lark:{:x}", Sha256::digest(bytes))).map_err(|_| ())
}
#[expect(
    clippy::result_unit_err,
    reason = "Preserve the existing parsing error contract across the crate extraction."
)]
pub fn original_id(identity: &NativeLarkIdentity, id: &str) -> Result<EventId, ()> {
    digest_id("message", identity, id)
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
