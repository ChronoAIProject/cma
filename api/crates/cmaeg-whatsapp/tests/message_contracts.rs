use cmaeg_core::{
    activity::{AttachmentKind, MediaVariant},
    channel::{AdmissionPolicy, Source},
};
use cmaeg_whatsapp::whatsapp::{
    media, message_changes, shared_facts,
    webhook::{self, Content, Error, Message},
};
use serde_json::{json, Value};

#[test]
fn retained_content_and_message_bytes_are_stable() {
    for encoded in [
        r#"{"kind":"flow","card":"fixture-card","revision":1,"context":"wamid.parent","fields":{"a":true,"z":"李"}}"#,
        r#"{"kind":"text","text":"hello 李"}"#,
        r#"{"kind":"media","caption":"caption","attachment":{"reference":"whatsapp:45678","kind":"image","variant":"image"}}"#,
        r#"{"kind":"edit","target":"wamid.original","text":"changed","media":null}"#,
        r#"{"kind":"edit","target":"wamid.original","text":"caption","media":{"reference":"whatsapp:45678","kind":"image","variant":"image"}}"#,
        r#"{"kind":"revoke","target":"wamid.original"}"#,
        r#"{"kind":"reaction","target":"wamid.original","emoji":"👍"}"#,
        r#"{"kind":"control","locator":"cw1b:fixture","context":"wamid.parent"}"#,
    ] {
        let content: Content = serde_json::from_str(encoded).unwrap();
        assert_eq!(serde_json::to_vec(&content).unwrap(), encoded.as_bytes());
        let private = format!(
            r#"{{"id":"wamid.fixture","sender":"447700900123","timestamp":1800000000,"content":{encoded}}}"#
        );
        let mut message: Message = serde_json::from_str(&private).unwrap();
        assert_eq!(serde_json::to_vec(&message).unwrap(), private.as_bytes());
        assert_eq!(message.content, content);
        assert_eq!(message.conversation(), "447700900123");
        message.group_id = Some("1234567890123456".into());
        let group = format!(
            r#"{{"id":"wamid.fixture","sender":"447700900123","group_id":"1234567890123456","timestamp":1800000000,"content":{encoded}}}"#
        );
        assert_eq!(serde_json::to_vec(&message).unwrap(), group.as_bytes());
        assert_eq!(message.conversation(), "1234567890123456");
        let mut unknown: Value = serde_json::from_str(&private).unwrap();
        unknown["unexpected"] = true.into();
        assert!(serde_json::from_value::<Message>(unknown).is_err());
        let mut unknown: Value = serde_json::from_str(encoded).unwrap();
        unknown["unexpected"] = true.into();
        assert!(serde_json::from_value::<Content>(unknown).is_err());
    }
}

#[test]
fn event_identity_hashes_the_ordered_source_tuple() {
    for (app, account, message, digest) in [
        (
            "12345",
            "23456",
            "wamid.original",
            "04c3f9b2761f579cfc8a6d846e69dc68e79d906112c3035f43f83f9c8bd80b9d",
        ),
        (
            "23456",
            "12345",
            "wamid.original",
            "ce2574f9d90d6a0a76ee297e87dc3f3483f7412aca58ddeecad78beec224d221",
        ),
        (
            "12345",
            "23456",
            "wamid.other",
            "478a84da36423b94aab1ec6c3662f74c701d8890ad6b7e2b18ce95655e05596d",
        ),
    ] {
        let source = Source::Whatsapp {
            app_id: app.into(),
            waba_id: account.into(),
            phone_number_id: "34567".into(),
            group_ids: vec![],
            message_events: false,
            forms_enabled: false,
            admission: AdmissionPolicy::All {},
        };
        assert_eq!(
            webhook::event_id(&source, message).unwrap().as_str(),
            format!("whatsapp:{digest}")
        );
    }
    assert_eq!(webhook::hex(&[0, 1, 15, 16, 255]), "00010f10ff");
}

fn raw_media(kind: &str) -> Value {
    json!({"type":kind, (kind):{"id":"45678", "sha256":"11".repeat(32),
        "caption":"caption", "filename":"Report\u{202e}.txt", "mime_type":"audio/ogg; codecs=opus",
        "url":"https://untrusted.invalid/media", "voice":true, "animated":true}})
}

#[test]
fn media_preserves_normalized_facts_and_ignores_provider_urls() {
    for (kind, expected, variant) in [
        ("image", AttachmentKind::Image, MediaVariant::Image),
        ("document", AttachmentKind::File, MediaVariant::Document),
        ("audio", AttachmentKind::Audio, MediaVariant::Voice),
        ("video", AttachmentKind::Video, MediaVariant::Video),
        ("sticker", AttachmentKind::Image, MediaVariant::Sticker),
    ] {
        let raw = raw_media(kind);
        let result = media::extract(&raw, kind, "wamid.original").unwrap();
        let Content::Media {
            caption,
            attachment,
        } = &result
        else {
            panic!()
        };
        assert_eq!(
            (attachment.kind, attachment.variant),
            (expected, Some(variant))
        );
        assert_eq!(
            caption,
            if matches!(kind, "image" | "document" | "video") {
                "caption"
            } else {
                ""
            }
        );
        assert_eq!(
            attachment.filename.as_deref(),
            (kind == "document").then_some("Report.txt")
        );
        assert_eq!(attachment.mime_type.as_deref(), Some("audio/ogg"));
        let facts = serde_json::to_value(attachment).unwrap();
        assert_eq!(
            facts["source"],
            json!({"type":"whatsapp", "message_id":"wamid.original", "media_id":"45678", "sha256":"11".repeat(32)})
        );
        assert_eq!(facts["reference"], "whatsapp:45678");
        assert_eq!(
            facts.as_object().unwrap().len(),
            if kind == "document" { 6 } else { 5 }
        );
        let mut changed = raw.clone();
        changed[kind]["url"] = json!({"ignored":true});
        assert_eq!(
            media::extract(&changed, kind, "wamid.original").unwrap(),
            result
        );
        changed[kind]["sha256"] = "ERERERERERERERERERERERERERERERERERERERERERE=".into();
        assert_eq!(
            media::extract(&changed, kind, "wamid.original").unwrap(),
            result
        );
    }
    for voice in [Value::Null, json!(false)] {
        let mut raw = raw_media("audio");
        raw["audio"].as_object_mut().unwrap().remove("voice");
        if voice != Value::Null {
            raw["audio"]["voice"] = voice;
        }
        let Content::Media { attachment, .. } =
            media::extract(&raw, "audio", "wamid.original").unwrap()
        else {
            panic!()
        };
        assert_eq!(attachment.variant, Some(MediaVariant::Audio));
    }
}

#[test]
fn media_validates_scalar_types_and_byte_limits() {
    for (kind, field, limit) in [
        ("image", "caption", 32768),
        ("document", "filename", 4096),
        ("image", "mime_type", 512),
    ] {
        let mut raw = raw_media(kind);
        raw[kind][field] = "x".repeat(limit).into();
        assert!(media::extract(&raw, kind, "wamid.original").is_ok());
        for bad in [json!("x".repeat(limit + 1)), Value::Null, json!(false)] {
            raw[kind][field] = bad;
            assert_eq!(
                media::extract(&raw, kind, "wamid.original"),
                Err(Error::Message)
            );
        }
    }
    for (kind, field, bad) in [
        ("audio", "voice", json!("true")),
        ("sticker", "animated", Value::Null),
        ("image", "id", json!("45678/path")),
        ("image", "sha256", json!("11".repeat(31))),
        ("image", "sha256", json!("z".repeat(64))),
    ] {
        let mut raw = raw_media(kind);
        raw[kind][field] = bad;
        assert_eq!(
            media::extract(&raw, kind, "wamid.original"),
            Err(Error::Message)
        );
    }
}

fn edit(message: Value) -> Value {
    json!({"from":"447700900123", "edit":{"original_message_id":"wamid.original", "message":message}})
}

#[test]
fn edits_reject_ambiguous_mismatched_and_unsupported_facts() {
    let base = edit(json!({"type":"text", "text":{"body":"updated"}}));
    let parsed = message_changes::extract(&base, "edit", "wamid.edit").unwrap();
    assert_eq!(
        parsed,
        Content::Edit {
            target: "wamid.original".into(),
            text: "updated".into(),
            media: None
        }
    );
    assert!(message_changes::matches_original(
        &parsed,
        &Content::Text { text: "old".into() }
    ));
    for (pointer, value) in [
        ("/edit/original_message_id", json!("wamid.edit")),
        ("/edit/message/from", json!("447700900999")),
        ("/edit/message/id", json!("wamid.other")),
        ("/edit/message/group_id", json!("1234567890123456")),
        ("/edit/message/image", json!({})),
        ("/edit/message/type", json!("contacts")),
        ("/edit/message/type", json!("audio")),
        ("/edit/message/text/body", json!("")),
        ("/edit/message/text/body", json!("x".repeat(32769))),
        ("/revoke", json!({})),
        ("/text", json!({})),
    ] {
        let mut raw = base.clone();
        let (parent, field) = pointer.rsplit_once('/').unwrap();
        raw.pointer_mut(parent).unwrap()[field] = value;
        assert_eq!(
            message_changes::extract(&raw, "edit", "wamid.edit"),
            Err(Error::Message),
            "{pointer}"
        );
    }
    let revoke = json!({"revoke":{"original_message_id":"wamid.original"}});
    let parsed = message_changes::extract(&revoke, "revoke", "wamid.revoke").unwrap();
    assert_eq!(
        parsed,
        Content::Revoke {
            target: "wamid.original".into()
        }
    );
    assert!(!message_changes::matches_original(&parsed, &parsed));
    for field in ["edit", "text"] {
        let mut raw = revoke.clone();
        raw[field] = json!({});
        assert_eq!(
            message_changes::extract(&raw, "revoke", "wamid.revoke"),
            Err(Error::Message)
        );
    }
}

#[test]
fn caption_edits_require_exact_retained_media_source_kind_and_variant() {
    for kind in ["image", "document", "video"] {
        let raw = raw_media(kind);
        let original = media::extract(&raw, kind, "wamid.original").unwrap();
        let mut changed = raw.clone();
        changed[kind]["caption"] = "new caption".into();
        let parsed = message_changes::extract(&edit(changed), "edit", "wamid.edit").unwrap();
        assert!(message_changes::matches_original(&parsed, &original));
        for field in ["source", "kind", "variant"] {
            let mut changed = original.clone();
            let Content::Media { attachment, .. } = &mut changed else {
                panic!()
            };
            match field {
                "source" => attachment.source = None,
                "kind" => attachment.kind = AttachmentKind::Other,
                _ => attachment.variant = Some(MediaVariant::Sticker),
            }
            assert!(
                !message_changes::matches_original(&parsed, &changed),
                "{field}"
            );
        }
        assert!(!message_changes::matches_original(
            &parsed,
            &Content::Text {
                text: "caption".into()
            }
        ));
    }
}

#[test]
fn shared_facts_render_quoted_display_text_without_provider_authority() {
    let contact = json!({"name":{"formatted_name":"Alice\"; Phone: \"999"}, "phones":[{"phone":"+1 (650) 555-0123", "wa_id":"99999"}], "url":"https://untrusted.invalid"});
    assert_eq!(shared_facts::extract(&json!({"contacts":[contact]}), "contacts").unwrap(), Content::Text {
        text:"Shared contacts:\n1. Name: \"Alice\\\"; Phone: \\\"999\"; Phone: \"+1 (650) 555-0123\"".into()
    });
    let place = json!({"location":{"latitude":1.25,"longitude":-2.5,"name":"Meeting 李","address":"1 Example Road","url":"https://untrusted.invalid"}});
    assert_eq!(shared_facts::extract(&place, "location").unwrap(), Content::Text {
        text:"Shared location:\nLatitude: 1.25\nLongitude: -2.5\nName: \"Meeting 李\"\nAddress: \"1 Example Road\"".into()
    });
    for (field, bad) in [
        ("latitude", json!(90.001)),
        ("longitude", json!(-180.001)),
        ("latitude", json!("1")),
        ("latitude", Value::Null),
        ("longitude", json!(1e300)),
        ("address", json!("x".repeat(1025))),
    ] {
        let mut raw = place.clone();
        raw["location"][field] = bad;
        assert_eq!(shared_facts::extract(&raw, "location"), Err(Error::Message));
    }
}

#[test]
fn contact_counts_field_bytes_and_rendered_bytes_are_bounded() {
    let contact = json!({"name":{"formatted_name":"x".repeat(256)}, "phones":vec![json!({"phone":"1".repeat(80)});5]});
    assert!(
        shared_facts::extract(&json!({"contacts":vec![contact.clone();10]}), "contacts").is_ok()
    );
    for count in [0, 11] {
        assert_eq!(
            shared_facts::extract(&json!({"contacts":vec![contact.clone();count]}), "contacts"),
            Err(Error::Message)
        );
    }
    for (pointer, bad) in [
        ("/name/formatted_name", json!("é".repeat(129))),
        ("/name/formatted_name", json!("A\nB")),
        ("/name/formatted_name", json!("A\u{202e}B")),
        ("/phones/0/phone", json!("1".repeat(81))),
        ("/phones/0/phone", json!("---")),
        ("/phones/0/phone", Value::Null),
        ("/phones", json!(vec![json!({"phone":"123"}); 6])),
    ] {
        let mut bad_contact = contact.clone();
        *bad_contact.pointer_mut(pointer).unwrap() = bad;
        assert_eq!(
            shared_facts::extract(&json!({"contacts":[bad_contact]}), "contacts"),
            Err(Error::Message)
        );
    }
    let mut expanded = contact;
    expanded["name"]["formatted_name"] = "\\".repeat(256).into();
    assert_eq!(
        shared_facts::extract(&json!({"contacts":vec![expanded;10]}), "contacts"),
        Err(Error::Message)
    );
}
