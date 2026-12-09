//! Message request bodies and exact single-message receipt identity.
use crate::{positive_id, Error};
use serde_json::{json, Value};

pub fn text_body(chat: &str, thread: Option<&str>, text: &str, markup: Option<&Value>) -> Value {
    let mut body = json!({"chat_id":chat,"text":text});
    if let Some(thread) = thread {
        body["message_thread_id"] = thread.into();
    }
    if let Some(markup) = markup {
        body["reply_markup"] = markup.clone();
    }
    body
}

pub fn typing_body(chat: &str, thread: Option<&str>) -> Value {
    let mut body = json!({"chat_id":chat,"action":"typing"});
    if let Some(thread) = thread {
        body["message_thread_id"] = thread.into();
    }
    body
}

pub fn message_identity(value: &Value, chat: &str, thread: Option<&str>) -> Result<String, Error> {
    let actual_chat = value["chat"]["id"].as_i64().map(|id| id.to_string());
    let actual_thread = value
        .get("message_thread_id")
        .map(positive_id)
        .transpose()?;
    // Single-message methods cannot produce albums. Album reactions target the
    // first surviving member, so an album does not prove single-message scope.
    if actual_chat.as_deref() != Some(chat)
        || actual_thread.as_deref() != thread
        || value.get("media_group_id").is_some()
    {
        return Err(Error::Unconfirmed);
    }
    positive_id(&value["message_id"])
}
