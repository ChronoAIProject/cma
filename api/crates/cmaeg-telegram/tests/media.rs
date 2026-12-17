use cmaeg_telegram::{
    media::{observe_media, MediaObservation},
    presentation::{self, CaptionEntity, Presentation},
    Error, MediaKind,
};
use serde_json::{json, Value};

fn document(caption: &str) -> Value {
    json!({"message_id":800,"chat":{"id":-42},"message_thread_id":7,
        "from":{"id":77,"is_bot":true},"caption":caption,
        "document":{"file_id":"locator","file_unique_id":"stable",
            "file_name":"report.bin","mime_type":"application/octet-stream","file_size":4}})
}

fn observed(body: &Value, kind: MediaKind) -> Result<MediaObservation, Error> {
    observe_media(body, "77", "-42", Some("7"), "800", kind)
}

#[test]
fn receipts_require_the_exact_bot_chat_topic_message_and_media_family() {
    let original = document("caption");
    assert!(observed(&original, MediaKind::Document).unwrap().eligible);
    for (pointer, value) in [
        ("/from/id", json!(78)),
        ("/from/is_bot", json!(false)),
        ("/chat/id", json!(-43)),
        ("/message_thread_id", json!(8)),
        ("/message_id", json!(801)),
        ("/caption", Value::Null),
        ("/caption", json!("😀".repeat(513))),
        ("/document/file_id", json!("../bad")),
        ("/document/file_unique_id", json!("")),
        ("/document/file_size", json!(0)),
        ("/document/file_name", json!("bad\nname")),
        ("/document/mime_type", json!("x".repeat(256))),
    ] {
        let mut body = original.clone();
        *body.pointer_mut(pointer).unwrap() = value;
        assert_eq!(
            observed(&body, MediaKind::Document),
            Err(Error::Unconfirmed),
            "{pointer}"
        );
    }
    for field in [
        "media_group_id",
        "reply_markup",
        "business_connection_id",
        "sender_business_bot",
        "photo",
        "voice",
        "text",
        "paid_media",
        "live_photo",
    ] {
        let mut body = original.clone();
        body[field] = Value::Null;
        assert_eq!(
            observed(&body, MediaKind::Document),
            Err(Error::Unconfirmed),
            "{field}"
        );
    }
    for value in [Value::Null, json!(true), json!({}), json!([])] {
        assert_eq!(
            observed(&value, MediaKind::Document),
            Err(Error::Unconfirmed)
        );
    }
    for kind in [MediaKind::Voice, MediaKind::Animation, MediaKind::Sticker] {
        assert_eq!(observed(&original, kind), Err(Error::Unconfirmed));
    }
}

#[test]
fn photos_keep_sorted_unique_variants_and_require_dimensions() {
    let mut body = document("");
    body.as_object_mut().unwrap().remove("document");
    let small = json!({"file_id":"small","file_unique_id":"small_unique","width":90,"height":90});
    let large =
        json!({"file_id":"large","file_unique_id":"large_unique","width":1280,"height":1280});
    body["photo"] = json!([small, large]);
    let files = observed(&body, MediaKind::Photo).unwrap().files;
    assert_eq!(
        files.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["large_unique", "small_unique"]
    );
    assert_eq!(files[1].locator.as_deref(), Some("small"));
    for invalid in [
        json!([]),
        json!([small, small]),
        json!([{"file_id":"x","file_unique_id":"y","width":1}]),
        Value::Array(vec![small; 25]),
    ] {
        body["photo"] = invalid;
        assert_eq!(observed(&body, MediaKind::Photo), Err(Error::Unconfirmed));
    }
}

#[test]
fn automatic_entities_use_utf16_scalar_boundaries_and_disjoint_spans() {
    let mut body = document("😀 https://example.com #tag");
    body["caption_entities"] = json!([
        {"type":"hashtag","offset":23,"length":4},
        {"type":"url","offset":3,"length":19}
    ]);
    let entities = observed(&body, MediaKind::Document)
        .unwrap()
        .presentation
        .entities;
    assert_eq!(entities[0].offset, 3);
    for entity in [
        json!({"type":"url","offset":1,"length":1}),
        json!({"type":"url","offset":3,"length":0}),
        json!({"type":"url","offset":3,"length":25}),
        json!({"type":"url","offset":u32::MAX,"length":2}),
        json!({"type":"url","offset":u64::MAX,"length":2}),
        json!({"type":"url","offset":3.0,"length":19}),
        json!({"type":"text_link","offset":3,"length":19}),
        json!({"type":"url","offset":3,"length":19,"url":"https://other.example"}),
        json!({"type":"url","offset":3,"extra":19}),
        json!(["url", 3]),
        json!(["url", 3, 19, "extra"]),
    ] {
        body["caption_entities"] = json!([entity]);
        assert_eq!(
            observed(&body, MediaKind::Document),
            Err(Error::Unconfirmed)
        );
    }
    for entities in [
        json!([{"type":"url","offset":3,"length":19},{"type":"url","offset":3,"length":19}]),
        json!([{"type":"url","offset":3,"length":19},{"type":"hashtag","offset":21,"length":4}]),
        Value::Null,
        json!({}),
    ] {
        body["caption_entities"] = entities;
        assert_eq!(
            observed(&body, MediaKind::Document),
            Err(Error::Unconfirmed)
        );
    }
    body["caption_entities"] = json!([["url", 3, 19]]);
    assert_eq!(
        observed(&body, MediaKind::Document)
            .unwrap()
            .presentation
            .entities,
        vec![entities[0].clone()]
    );
}

#[test]
fn entity_retention_limits_distinguish_observation_from_edit_eligibility() {
    for (count, eligible) in [(128, true), (129, false)] {
        let mut body = document(&"a ".repeat(count));
        body["caption_entities"] = Value::Array(
            (0..count)
                .map(|i| json!({"type":"mention","offset":2*i,"length":1}))
                .collect(),
        );
        assert_eq!(
            observed(&body, MediaKind::Document).unwrap().eligible,
            eligible
        );
    }
    let too_many =
        json!({"caption_entities":vec![json!({"type":"mention","offset":0,"length":1});1025]});
    assert_eq!(
        presentation::observe(&too_many, "a", MediaKind::Document),
        Err(Error::Unconfirmed)
    );
}

#[test]
fn replacing_captions_clears_entities_and_retains_photo_presentation() {
    let presentation = Presentation {
        entities: vec![CaptionEntity {
            r#type: "url".into(),
            offset: 3,
            length: 19,
        }],
        caption_above: true,
        spoiler: true,
    };
    for replace_caption in [false, true] {
        for replacement in [false, true] {
            let mut payload = json!({"caption":"example"});
            presentation::apply(
                &mut payload,
                Some(&presentation),
                replace_caption,
                replacement,
                MediaKind::Photo,
            )
            .unwrap();
            assert_eq!(
                payload["caption_entities"],
                if replace_caption {
                    json!([])
                } else {
                    json!([{"type":"url","offset":3,"length":19}])
                }
            );
            assert_eq!(payload["show_caption_above_media"], true);
            assert_eq!(
                payload.get("has_spoiler"),
                replacement.then_some(&Value::Bool(true))
            );
            assert!(payload.get("parse_mode").is_none());
        }
    }
    let mut payload = json!({});
    presentation::apply(&mut payload, None, false, true, MediaKind::Photo).unwrap();
    assert_eq!(payload, json!({"caption_entities":[]}));
    for field in ["has_media_spoiler", "show_caption_above_media"] {
        let mut body = document("caption");
        body[field] = true.into();
        assert!(observed(&body, MediaKind::Document).is_err());
        body[field] = json!("true");
        assert!(observed(&body, MediaKind::Document).is_err());
    }
}

#[test]
fn metadata_retains_stable_facts_and_removes_only_file_locators() {
    let mut asset = json!({"thumbnail":{"file_id":"old","file_unique_id":"thumb","width":40,"height":30},"ignored":true});
    let original = presentation::asset_metadata(&asset).unwrap();
    asset["thumbnail"]["file_id"] = "new".into();
    assert_eq!(presentation::asset_metadata(&asset).unwrap(), original);
    asset["thumbnail"]["file_unique_id"] = "other".into();
    assert_ne!(presentation::asset_metadata(&asset).unwrap(), original);
    for value in [
        json!("x".repeat(1025)),
        json!("a\nb"),
        json!(vec![0; 25]),
        json!({"a":{"b":{"c":{"d":0}}}}),
    ] {
        asset["thumbnail"] = value;
        assert_eq!(
            presentation::asset_metadata(&asset),
            Err(Error::Unconfirmed)
        );
    }
}
