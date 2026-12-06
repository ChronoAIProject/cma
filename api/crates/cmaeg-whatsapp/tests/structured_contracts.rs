use cmaeg_core::message::StructuredContent;
use cmaeg_whatsapp::whatsapp::structured::{payload, PayloadError};
use serde_json::{json, Value};

fn build(content: Value) -> Result<Value, PayloadError> {
    payload(
        "34567",
        "447700900123",
        "wamid.original",
        &serde_json::from_value(content).unwrap(),
    )
}

#[test]
fn contact_names_preserve_optional_last_name_and_private_reply_context() {
    for (last, formatted) in [(None, "Alice"), (Some("Example"), "Alice Example")] {
        let mut content =
            json!({"type":"contact", "phone_number":"+15550123", "first_name":"Alice"});
        let mut name = json!({"first_name":"Alice", "formatted_name":formatted});
        if let Some(last) = last {
            content["last_name"] = last.into();
            name["last_name"] = last.into();
        }
        assert_eq!(
            build(content).unwrap(),
            json!({
                "messaging_product":"whatsapp", "recipient_type":"individual", "to":"447700900123",
                "context":{"message_id":"wamid.original"}, "type":"contacts",
                "contacts":[{"name":name, "phones":[{"phone":"+15550123"}]}]
            })
        );
    }
}

#[test]
fn location_and_venue_coordinates_remain_strings() {
    for (content, location) in [
        (
            json!({"type":"location", "latitude":1.25, "longitude":-2.5}),
            json!({"latitude":"1.25", "longitude":"-2.5"}),
        ),
        (
            json!({"type":"venue", "latitude":90, "longitude":180, "title":"Meeting 李", "address":"1 Example Road"}),
            json!({"latitude":"90", "longitude":"180", "name":"Meeting 李", "address":"1 Example Road"}),
        ),
    ] {
        assert_eq!(
            build(content).unwrap(),
            json!({
                "messaging_product":"whatsapp", "recipient_type":"individual", "to":"447700900123",
                "context":{"message_id":"wamid.original"}, "type":"location", "location":location
            })
        );
    }
}

#[test]
fn unsupported_data_and_invalid_destinations_fail_before_sending() {
    for content in [
        json!({"type":"contact", "phone_number":"123", "first_name":"Alice", "vcard":""}),
        json!({"type":"location", "latitude":1, "longitude":2, "horizontal_accuracy":0}),
        json!({"type":"location", "latitude":91, "longitude":2}),
        json!({"type":"location", "latitude":1, "longitude":-181}),
        json!({"type":"venue", "latitude":1, "longitude":2, "title":"", "address":"Street"}),
        json!({"type":"contact", "phone_number":"123", "first_name":"A\nB"}),
    ] {
        assert_eq!(build(content), Err(PayloadError::Invalid));
    }
    let content = StructuredContent::Location {
        latitude: 1.0,
        longitude: 2.0,
        horizontal_accuracy: None,
    };
    for (phone, recipient, parent) in [
        ("../phone", "447700900123", "wamid.original"),
        ("34567", "group@example", "wamid.original"),
        ("34567", "447700900123", ""),
    ] {
        assert_eq!(
            payload(phone, recipient, parent, &content),
            Err(PayloadError::Invalid)
        );
    }
    for latitude in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let content = StructuredContent::Location {
            latitude,
            longitude: 2.0,
            horizontal_accuracy: None,
        };
        assert_eq!(
            payload("34567", "447700900123", "wamid.original", &content),
            Err(PayloadError::Invalid)
        );
    }
}

#[test]
fn largest_valid_escaped_fields_stay_within_the_serialized_payload_bound() {
    for content in [
        json!({"type":"contact", "phone_number":"1".repeat(128), "first_name":"\\".repeat(1024), "last_name":"\"".repeat(1024)}),
        json!({"type":"venue", "latitude":-90, "longitude":-180, "title":"\"".repeat(1024), "address":"\\".repeat(4096)}),
    ] {
        let typed: StructuredContent = serde_json::from_value(content).unwrap();
        assert!(typed.validate().is_ok());
        let body = payload("34567", "447700900123", "wamid.original", &typed).unwrap();
        assert!(serde_json::to_vec(&body).unwrap().len() <= 32 * 1024);
    }
    for (field, oversized) in [
        ("first_name", "x".repeat(1025)),
        ("last_name", "x".repeat(1025)),
        ("phone_number", "1".repeat(129)),
    ] {
        let mut content = json!({"type":"contact", "phone_number":"123", "first_name":"Alice"});
        content[field] = oversized.into();
        assert_eq!(build(content), Err(PayloadError::Invalid));
    }
}
