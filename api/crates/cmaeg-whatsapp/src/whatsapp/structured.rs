//! Typed contact/location payload construction without authorization or transport.
use cmaeg_core::{
    channel::whatsapp::{valid_message_id, valid_meta_id},
    message::StructuredContent,
};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadError {
    Invalid,
}

pub fn payload(
    phone: &str,
    recipient: &str,
    parent: &str,
    content: &StructuredContent,
) -> Result<Value, PayloadError> {
    if !valid_meta_id(phone) || !valid_meta_id(recipient) || !valid_message_id(parent) {
        return Err(PayloadError::Invalid);
    }
    content.validate().map_err(|_| PayloadError::Invalid)?;
    let (kind, value) = match content {
        StructuredContent::Contact {
            phone_number,
            first_name,
            last_name,
            vcard: None,
        } => {
            let formatted = last_name
                .as_ref()
                .map_or_else(|| first_name.clone(), |last| format!("{first_name} {last}"));
            let mut name = json!({"formatted_name": formatted, "first_name": first_name});
            if let Some(last) = last_name {
                name["last_name"] = last.clone().into();
            }
            (
                "contacts",
                json!([{"name": name, "phones": [{"phone": phone_number}]}]),
            )
        }
        StructuredContent::Location {
            latitude,
            longitude,
            horizontal_accuracy: None,
        } => (
            "location",
            json!({"latitude":latitude.to_string(), "longitude":longitude.to_string()}),
        ),
        StructuredContent::Venue {
            latitude,
            longitude,
            title,
            address,
        } => (
            "location",
            json!({"latitude":latitude.to_string(), "longitude":longitude.to_string(), "name":title, "address":address}),
        ),
        // Meta has no vCard or accuracy member in these message payloads.
        // Explicit unsupported data must never be silently discarded.
        _ => return Err(PayloadError::Invalid),
    };
    let mut body = json!({"messaging_product":"whatsapp", "recipient_type":"individual", "to":recipient,
        "context":{"message_id":parent}, "type":kind});
    body[kind] = value;
    if serde_json::to_vec(&body)
        .map_err(|_| PayloadError::Invalid)?
        .len()
        > 32 * 1024
    {
        return Err(PayloadError::Invalid);
    }
    Ok(body)
}
