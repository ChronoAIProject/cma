use cmaeg_telegram::{
    album::{album_supported, confirm_album, input_media},
    Error, MediaKind,
};
use serde_json::{json, Value};

fn album() -> Value {
    json!([
        {"message_id":800,"chat":{"id":-42,"type":"supergroup"},"message_thread_id":7,
            "from":{"id":77,"is_bot":true},"media_group_id":"group","photo":[{}],"caption":"first"},
        {"message_id":801,"chat":{"id":-42,"type":"supergroup"},"message_thread_id":7,
            "from":{"id":77,"is_bot":true},"media_group_id":"group","video":{}}
    ])
}
fn confirmed(value: &Value) -> Result<String, Error> {
    confirm_album(
        value,
        "77",
        "-42",
        Some("7"),
        &[MediaKind::Photo, MediaKind::Video],
        &[Some("first".into()), None],
    )
}

#[test]
fn album_families_and_attachment_bodies_preserve_order_and_captions() {
    use MediaKind::*;
    for kinds in [
        vec![Photo, Video],
        vec![Video, Photo],
        vec![Document, Document],
        vec![Audio, Audio],
    ] {
        assert!(album_supported(&kinds, 10));
    }
    for kinds in [
        vec![],
        vec![Photo],
        vec![Photo; 11],
        vec![Photo, Document],
        vec![Audio, Video],
        vec![Voice, Voice],
        vec![Animation, Animation],
        vec![Sticker, Sticker],
    ] {
        assert!(!album_supported(&kinds, 10));
    }
    assert!(!album_supported(&[Photo, Video], 1));
    assert_eq!(
        input_media(Photo, "attachment_0", Some("😀 \"hello\"")),
        json!({"type":"photo","media":"attach://attachment_0","caption":"😀 \"hello\""})
    );
    assert_eq!(
        input_media(Video, "attachment_1", None),
        json!({"type":"video","media":"attach://attachment_1"})
    );
    assert_eq!(
        input_media(Document, "attachment_2", Some(""))["caption"],
        ""
    );
    assert_eq!(confirmed(&album()), Ok("800".into()));
}

#[test]
fn every_album_member_must_confirm_identity_group_family_and_caption() {
    for (pointer, value) in [
        ("/1/message_id", json!(800)),
        ("/1/message_id", json!(0)),
        ("/1/chat/id", json!(-43)),
        ("/1/from/id", json!(78)),
        ("/1/from/is_bot", json!(false)),
        ("/1/message_thread_id", json!(8)),
        ("/1/message_thread_id", Value::Null),
        ("/1/media_group_id", json!("other")),
        ("/1/media_group_id", json!("")),
        ("/1/media_group_id", json!("g\nr")),
        ("/1/media_group_id", json!("g".repeat(129))),
        ("/0/photo", json!([])),
        ("/1/video", json!([])),
        ("/0/caption", json!("changed")),
    ] {
        let mut value_with_defect = album();
        *value_with_defect.pointer_mut(pointer).unwrap() = value;
        assert_eq!(
            confirmed(&value_with_defect),
            Err(Error::Unconfirmed),
            "{pointer}"
        );
    }
    let mut value = album();
    value.as_array_mut().unwrap().pop();
    assert_eq!(confirmed(&value), Err(Error::Unconfirmed));
    for value in [json!(true), json!([]), json!({})] {
        assert_eq!(confirmed(&value), Err(Error::Unconfirmed));
    }
    assert_eq!(
        confirm_album(
            &album(),
            "77",
            "-42",
            Some("7"),
            &[MediaKind::Photo, MediaKind::Video],
            &[]
        ),
        Err(Error::Unconfirmed)
    );
}

#[test]
fn channel_posts_allow_omitted_senders_but_reject_conflicting_sender_facts() {
    let mut value = album();
    for message in value.as_array_mut().unwrap() {
        message.as_object_mut().unwrap().remove("from");
        message["chat"]["type"] = "channel".into();
    }
    assert_eq!(confirmed(&value), Ok("800".into()));
    value[1]["sender_chat"] = json!({"id":-42,"type":"channel"});
    assert_eq!(confirmed(&value), Ok("800".into()));
    for sender in [
        json!({"id":-43,"type":"channel"}),
        json!({"id":-42,"type":"group"}),
        Value::Null,
    ] {
        value[1]["sender_chat"] = sender;
        assert_eq!(confirmed(&value), Err(Error::Unconfirmed));
    }
    value[1].as_object_mut().unwrap().remove("sender_chat");
    value[1]["chat"]["type"] = "supergroup".into();
    assert_eq!(confirmed(&value), Err(Error::Unconfirmed));
    value[1]["chat"]["type"] = "channel".into();
    value[1]["from"] = Value::Null;
    assert_eq!(confirmed(&value), Err(Error::Unconfirmed));
}
