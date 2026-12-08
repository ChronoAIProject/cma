//! Pure native API envelopes. Transport and authority checks belong to callers.
use cmaeg_core::channel::{native_lark::safe_id, NativeLarkReply};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Rejected,
    RateLimited,
    Unconfirmed,
}

/// Encodes an optional body within the native endpoint's 150 KiB limit.
pub fn encode_body(body: Option<Value>) -> Result<Vec<u8>, Error> {
    let bytes = body
        .map(|b| serde_json::to_vec(&b))
        .transpose()
        .map_err(|_| Error::Invalid)?
        .unwrap_or_default();
    // The official text endpoint allows 150 KB, including the double-encoded content.
    if bytes.len() > 150 * 1024 {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

/// Decodes a response after the caller checks HTTP status and body size.
pub fn decode_body(bytes: &[u8]) -> Result<Value, Error> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Unconfirmed)?;
    match value["code"].as_i64() {
        Some(0) => Ok(value),
        Some(_) => Err(Error::Rejected),
        None => Err(Error::Unconfirmed),
    }
}

pub fn check_text(text: &str) -> Result<(), Error> {
    if text.is_empty() || text.len() > 28 * 1024 {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn check_text_content(content: &Value) -> Result<(), Error> {
    if content.to_string().len() > 28 * 1024 {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// Builds a send envelope for a reply already validated by the caller.
pub fn send_request(reply: &NativeLarkReply, kind: &str, content: &Value) -> (String, Value) {
    send_request_with_uuid(reply, kind, content, None)
}

/// Builds a send envelope with an optional caller-derived opaque UUID.
pub fn send_request_with_uuid(
    reply: &NativeLarkReply,
    kind: &str,
    content: &Value,
    uuid: Option<&str>,
) -> (String, Value) {
    // Send to the retained chat so recalled originals remain replyable. Thread replies
    // use the retained original message; a platform rejection is never rerouted.
    let (path, mut body) = if reply.thread_id.is_some() {
        (
            format!("/open-apis/im/v1/messages/{}/reply", reply.message_id),
            json!({"msg_type":kind,"content":content.to_string(),"reply_in_thread":true}),
        )
    } else {
        (
            "/open-apis/im/v1/messages?receive_id_type=chat_id".into(),
            json!({"receive_id":reply.chat_id,"msg_type":kind,"content":content.to_string()}),
        )
    };
    if let Some(uuid) = uuid {
        body["uuid"] = json!(uuid);
    }
    (path, body)
}

/// Confirms the returned message belongs to the retained chat and thread.
pub fn sent_message(value: &Value, reply: &NativeLarkReply) -> Result<String, Error> {
    let message = &value["data"];
    let id = message["message_id"]
        .as_str()
        .filter(|id| safe_id(id) && id.starts_with("om_"))
        .ok_or(Error::Unconfirmed)?;
    if id == reply.message_id || message["chat_id"].as_str() != Some(&reply.chat_id) {
        return Err(Error::Unconfirmed);
    }
    let actual_thread = match message.get("thread_id") {
        None => None,
        Some(Value::String(id)) => (!id.is_empty()).then_some(id.as_str()),
        _ => return Err(Error::Unconfirmed),
    };
    if actual_thread != reply.thread_id.as_deref() {
        return Err(Error::Unconfirmed);
    }
    Ok(id.into())
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;

#[cfg(test)]
mod uuid_tests {
    use super::*;
    use crate::native_lark::test_support::identity;

    #[test]
    fn send_request_with_uuid_sets_or_omits_uuid_for_chat_and_thread() {
        let mut reply = NativeLarkReply {
            identity: identity(),
            chat_id: "oc_chat".into(),
            message_id: "om_original".into(),
            thread_id: None,
            revision: "fixture".into(),
            mentioned: false,
        };
        let content = json!({"text":"hello"});
        let (_, plain) = send_request_with_uuid(&reply, "text", &content, None);
        assert!(plain.get("uuid").is_none());
        let (_, keyed) = send_request_with_uuid(
            &reply,
            "text",
            &content,
            Some("11111111-2222-4333-8444-555555555555"),
        );
        assert_eq!(keyed["uuid"], "11111111-2222-4333-8444-555555555555");
        reply.thread_id = Some("omt_thread".into());
        let (_, plain_thread) = send_request_with_uuid(&reply, "text", &content, None);
        assert!(plain_thread.get("uuid").is_none());
        let (_, keyed_thread) = send_request_with_uuid(
            &reply,
            "text",
            &content,
            Some("11111111-2222-4333-8444-555555555555"),
        );
        assert_eq!(keyed_thread["uuid"], "11111111-2222-4333-8444-555555555555");
        assert_eq!(keyed_thread["reply_in_thread"], true);
    }
}
