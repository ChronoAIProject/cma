//! Ordered Telegram album construction and complete response confirmation.
use crate::{positive_id, Error, MediaKind};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Telegram permits mixed photos/videos, only documents, or only audio files.
pub fn album_supported(kinds: &[MediaKind], max_items: usize) -> bool {
    (2..=max_items).contains(&kinds.len())
        && (kinds
            .iter()
            .all(|kind| matches!(kind, MediaKind::Photo | MediaKind::Video))
            || kinds.iter().all(|kind| *kind == MediaKind::Document)
            || kinds.iter().all(|kind| *kind == MediaKind::Audio))
}

pub fn input_media(kind: MediaKind, attachment: &str, caption: Option<&str>) -> Value {
    let mut item = json!({"type":kind.field(),"media":format!("attach://{attachment}")});
    if let Some(caption) = caption {
        item["caption"] = caption.into();
    }
    item
}

pub fn confirm_album(
    value: &Value,
    bot: &str,
    chat: &str,
    thread: Option<&str>,
    kinds: &[MediaKind],
    captions: &[Option<String>],
) -> Result<String, Error> {
    if kinds.len() != captions.len() {
        return Err(Error::Unconfirmed);
    }
    let messages = value.as_array().ok_or(Error::Unconfirmed)?;
    if messages.len() != kinds.len() {
        return Err(Error::Unconfirmed);
    }
    let mut group = None;
    let mut ids = HashSet::new();
    let mut first = None;
    for ((value, kind), caption) in messages.iter().zip(kinds).zip(captions) {
        let id = positive_id(&value["message_id"])?;
        let actual_thread = value
            .get("message_thread_id")
            .map(positive_id)
            .transpose()?;
        let actual_group = value["media_group_id"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
            .ok_or(Error::Unconfirmed)?;
        let file = &value[kind.field()];
        let has_media = if *kind == MediaKind::Photo {
            file.as_array().is_some_and(|photos| !photos.is_empty())
        } else {
            file.is_object()
        };
        // Bot API Message.from may be absent for channel posts. sender_chat
        // is optional too; when supplied it must identify that same channel.
        let sender_matches = match value.get("from") {
            Some(sender) => {
                sender["id"].as_i64().map(|id| id.to_string()).as_deref() == Some(bot)
                    && sender["is_bot"] == true
            }
            None => {
                value["chat"]["type"] == "channel"
                    && value.get("sender_chat").is_none_or(|sender| {
                        sender["type"] == "channel" && sender["id"] == value["chat"]["id"]
                    })
            }
        };
        if value["chat"]["id"]
            .as_i64()
            .map(|id| id.to_string())
            .as_deref()
            != Some(chat)
            || actual_thread.as_deref() != thread
            || !sender_matches
            || group.is_some_and(|expected| expected != actual_group)
            || !ids.insert(id.clone())
            || !has_media
            || value["caption"].as_str().unwrap_or("") != caption.as_deref().unwrap_or("")
        {
            return Err(Error::Unconfirmed);
        }
        group = Some(actual_group);
        first.get_or_insert(id);
    }
    // The first ID is a delivery acknowledgement, never public effect authority.
    first.ok_or(Error::Unconfirmed)
}
