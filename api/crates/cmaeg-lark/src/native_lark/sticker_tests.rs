use super::*;
use serde_json::json;

#[test]
fn sticker_keys_are_retained_without_inventing_download_or_visual_facts() {
    let sticker = ReceivedSticker::parse(&json!({"file_key":"file_received"})).unwrap();
    assert_eq!(sticker.file_key(), "file_received");
    assert_eq!(format!("{sticker:?}"), "ReceivedSticker([retained key])");
    let attachment = sticker.attachment("om_original");
    assert_eq!(attachment.kind, AttachmentKind::Other);
    assert_eq!(attachment.variant, Some(MediaVariant::Sticker));
    assert!(attachment.source.is_none());
    assert!(attachment.thumbnail.is_none());
    assert!(attachment.emoji.is_none());
    assert!(!attachment.reference.contains(sticker.file_key()));
    assert_eq!(attachment, sticker.attachment("om_original"));
    assert_ne!(attachment, sticker.attachment("om_other"));
    let other = ReceivedSticker::parse(&json!({"file_key":"file_other"})).unwrap();
    assert_ne!(attachment, other.attachment("om_original"));
    let encoded = serde_json::to_value(&sticker).unwrap();
    assert_eq!(encoded, json!({"file_key":"file_received"}));
    assert_eq!(
        serde_json::from_value::<ReceivedSticker>(encoded).unwrap(),
        sticker
    );
}

#[test]
fn sticker_content_refuses_extra_facts_and_unsafe_keys() {
    for value in [
        json!(null),
        json!({}),
        json!({"file_key":1}),
        json!({"file_key":"file_ok", "emoji":"smile"}),
        json!({"image_key":"img_not_a_sticker"}),
        json!({"file_key":"file_ok", "url":"https://example.test/sticker"}),
    ] {
        assert!(ReceivedSticker::parse(&value).is_err(), "{value}");
    }
    for key in [
        "",
        "../file",
        "file key",
        "file%2Fkey",
        "https://example.test/file",
    ] {
        assert!(ReceivedSticker::parse(&json!({"file_key":key})).is_err());
    }
    assert!(ReceivedSticker::parse(&json!({"file_key":"k".repeat(1024)})).is_ok());
    assert!(ReceivedSticker::parse(&json!({"file_key":"k".repeat(1025)})).is_err());
}
