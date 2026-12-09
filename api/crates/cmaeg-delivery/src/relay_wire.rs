pub fn serialize_reply(
    message_id: &str,
    text: &str,
    markup: Option<&serde_json::Value>,
    thread_reply: bool,
) -> Result<Vec<u8>, serde_json::Error> {
    let mut body = serde_json::json!({"message_id":message_id,"reply":{"text":text,"metadata":markup.map(|value|serde_json::json!({"reply_markup":value}))}});
    if thread_reply {
        body["thread_reply"] = true.into();
    }
    serde_json::to_vec(&body)
}

pub fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}
