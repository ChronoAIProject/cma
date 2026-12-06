use super::*;
use cmaeg_core::{
    activity::{validate_attachments, SourceKind},
    channel::Platform,
};
use serde_json::json;

fn item<'a>(index: u8, image_key: Option<&'a str>, file_key: Option<&'a str>) -> MediaItem<'a> {
    MediaItem {
        index,
        image_key,
        file_key,
        filename: Some("envelope.txt"),
        mime_type: Some("application/octet-stream"),
        size_bytes: Some(12),
    }
}

#[test]
fn correlation_uses_the_first_exact_key_and_original_download_index() {
    let media = extract(
        "file",
        &json!({"file_key":"file_match"}),
        [
            item(0, Some("file_match"), Some("file_other")),
            item(7, None, Some("file_match")),
            item(9, None, Some("file_match")),
        ],
    )
    .unwrap();
    assert_eq!(media.correlation, Correlation::Matched);
    assert_eq!(
        media.attachment.source,
        Some(AttachmentSource::NyxidRelay { index: 7 })
    );
    assert_eq!(media.attachment.filename.as_deref(), Some("envelope.txt"));
    assert_eq!(media.attachment.size_bytes, Some(12));
    let unmatched = extract(
        "file",
        &json!({"file_key":"file_match"}),
        [item(0, Some("file_match"), None)],
    )
    .unwrap();
    assert_eq!(unmatched.correlation, Correlation::Unmatched);
    assert_eq!(unmatched.attachment.reference, "lark:file_match");
    assert!(unmatched.attachment.source.is_none());
    assert!(unmatched.attachment.size_bytes.is_none());
}

#[test]
fn invalid_keys_keep_unlocated_facts_and_durations_round_up_or_are_dropped() {
    for key in [
        json!(""),
        json!("has space"),
        json!("图片"),
        json!(7),
        json!("x".repeat(1025)),
    ] {
        let media = extract("image", &json!({"image_key":key}), []).unwrap();
        assert_eq!(media.correlation, Correlation::InvalidLocator);
        assert_eq!(media.attachment.reference, "lark:item-0");
        assert!(media.attachment.source.is_none());
    }
    for (duration, seconds) in [
        (json!(1), Some(1)),
        (json!(2001), Some(3)),
        (json!(86400000_u64), Some(86400)),
        (json!(86400001_u64), None),
        (json!(u64::MAX), None),
        (json!(-1), None),
        (json!("1000"), None),
    ] {
        let media = extract(
            "media",
            &json!({"file_key":"file_video", "duration":duration,
            "file_name":"raw.mp4", "image_key":"img_cover"}),
            [item(4, None, Some("file_video"))],
        )
        .unwrap();
        assert_eq!(media.attachment.duration_seconds, seconds);
        assert_eq!(media.attachment.filename.as_deref(), Some("raw.mp4"));
        assert_eq!(media.attachment.variant, Some(MediaVariant::Media));
        assert!(media.attachment.thumbnail.is_none());
        validate_attachments(
            &[media.attachment],
            &SourceKind::NyxidRelay {
                platform: Platform::Lark,
                route_id: "fixture-route".into(),
            },
            "/attachments",
        )
        .unwrap();
    }
    for kind in ["post", "sticker", "text", "IMAGE"] {
        assert!(extract(kind, &json!({"file_key":"file_unused"}), []).is_none());
    }
}

#[test]
fn keys_are_ascii_graphic_strings_of_at_most_1024_bytes() {
    for valid in [
        json!("img_v3_0abc-x"),
        json!("!~"),
        json!("k".repeat(1_024)),
    ] {
        assert_eq!(lark_key(Some(&valid)), valid.as_str());
    }
    for invalid in [
        Value::Null,
        json!(7),
        json!(["img_v3_k"]),
        json!(""),
        json!("k".repeat(1_025)),
        json!("has space"),
        json!("tab\tkey"),
        json!("bell\u{7}"),
        json!("img_é"),
        json!("文"),
    ] {
        assert_eq!(lark_key(Some(&invalid)), None, "{invalid}");
    }
    assert_eq!(lark_key(None), None);
}

#[test]
fn durations_round_milliseconds_up_and_ignore_non_integers() {
    for (milliseconds, seconds) in [
        (json!(0), 0),
        (json!(1), 1),
        (json!(1_000), 1),
        (json!(1_001), 2),
        (json!(2_000), 2),
        (json!(u64::MAX), u32::MAX),
    ] {
        assert_eq!(duration_seconds(Some(&milliseconds)), Some(seconds));
    }
    for invalid in [
        json!(-1),
        json!(2000.5),
        json!(2000.0),
        json!("2000"),
        Value::Null,
    ] {
        assert_eq!(duration_seconds(Some(&invalid)), None, "{invalid}");
    }
    assert_eq!(duration_seconds(None), None);
    // Over 86400 seconds the fact is dropped by normalization, never clamped.
    let long = extract(
        "audio",
        &json!({"file_key": "file_v3_a", "duration": 90_000_000_000_u64}),
        [],
    )
    .unwrap();
    assert_eq!(long.attachment.duration_seconds, None);
    assert_eq!(
        long.repairs.fields().collect::<Vec<_>>(),
        ["duration_seconds"]
    );
    let image = extract(
        "image",
        &json!({"image_key": "img_v3_k", "duration": 2_000}),
        [],
    )
    .unwrap();
    assert_eq!(image.attachment.duration_seconds, None);
}
