use super::super::test_support::{envelope, identity};
use super::*;
use cmaeg_core::channel::{AdmissionPolicy, LarkRegion};
use serde_json::json;
const NOW: i64 = 1_800_000_000;
fn source() -> NativeLarkSource {
    NativeLarkSource {
        separate_app: true,
        conversation_history: false,
        identity: identity(),
        admission: AdmissionPolicy::All {},
    }
}

#[test]
fn mentions_require_matching_bot_tenant_and_a_present_placeholder() {
    let source = source();
    let mut raw = text("om_original", "hello @_user_1", NOW);
    raw["event"]["message"]["mentions"] = json!([{
        "id":{"open_id":source.identity.bot_open_id},
        "tenant_key":source.identity.tenant_key,"key":"@_user_1"
    }]);
    assert!(matches!(
        extract(&source, &raw, NOW, None).unwrap(),
        Some(Message::Text {
            mentioned: true,
            ..
        })
    ));
    for (pointer, replacement) in [
        ("/event/message/mentions/0/id/open_id", json!("ou_other")),
        (
            "/event/message/mentions/0/tenant_key",
            json!("other_tenant"),
        ),
        ("/event/message/mentions/0/key", json!("@_missing")),
        ("/event/message/mentions/0/key", json!("")),
    ] {
        let mut changed = raw.clone();
        *changed.pointer_mut(pointer).unwrap() = replacement;
        assert!(matches!(
            extract(&source, &changed, NOW, None).unwrap(),
            Some(Message::Text {
                mentioned: false,
                ..
            })
        ));
    }
    raw["event"]["message"]["mentions"] = json!(vec![Value::Null; 129]);
    assert!(extract(&source, &raw, NOW, None).is_err());
}

#[test]
fn messages_keep_identity_and_serialization_separate_from_optional_quote_facts() {
    use cmaeg_core::activity::{QuoteRelation, QuotedMessage};
    let source = source();
    let raw = text("om_original", "hello", NOW);
    let quoted = QuotedMessage {
        relation: QuoteRelation::Reply,
        message_id: "om_parent".into(),
        content: None,
    };
    let message = extract(&source, &raw, NOW, Some(quoted.clone()))
        .unwrap()
        .unwrap();
    assert!(
        matches!(&message, Message::Text { quoted_message: Some(value), .. } if value == &quoted)
    );
    let encoded = serde_json::to_value(&message).unwrap();
    assert!(encoded.get("quoted_message").is_none());
    assert!(encoded.get("resources").is_none());
    assert!(encoded.get("received_sticker").is_none());
    assert_eq!(
        serde_json::from_value::<Message>(encoded).unwrap(),
        extract(&source, &raw, NOW, None).unwrap().unwrap()
    );
    let mut other = source.identity.clone();
    other.region = LarkRegion::Lark;
    assert_ne!(message.event_id(&source.identity), message.event_id(&other));
    assert_eq!(
        message.event_id(&source.identity),
        original_id(&source.identity, "om_original")
    );
    assert_eq!(message.message_id(), "om_original");
    assert_eq!(message.occurred_ms(), NOW * 1000);
    assert!(message.ordinary());
}

#[test]
fn timestamp_tenant_and_private_thread_checks_keep_the_original_boundaries() {
    let source = source();
    let raw = text("om_original", "hello", NOW);
    for timestamp in [
        "0".to_owned(),
        format!("0{}", NOW * 1000),
        ((NOW + 301) * 1000).to_string(),
        ((NOW - 7 * 86400) * 1000).to_string(),
    ] {
        let mut changed = raw.clone();
        changed["event"]["message"]["create_time"] = timestamp.into();
        assert!(extract(&source, &changed, NOW, None).is_err());
    }
    for timestamp in [
        ((NOW + 300) * 1000).to_string(),
        ((NOW - 7 * 86400 + 1) * 1000).to_string(),
    ] {
        let mut changed = raw.clone();
        changed["event"]["message"]["create_time"] = timestamp.into();
        assert!(extract(&source, &changed, NOW, None).is_ok());
    }
    let mut changed = raw.clone();
    changed["event"]["sender"]["tenant_key"] = "other_tenant".into();
    assert!(extract(&source, &changed, NOW, None).is_err());
    let mut changed = raw.clone();
    changed["event"]["message"]["thread_id"] = "omt_thread".into();
    assert!(extract(&source, &changed, NOW, None).is_err());
    changed["event"]["message"]["chat_type"] = "group".into();
    assert!(extract(&source, &changed, NOW, None).is_ok());
}

#[test]
fn sticker_and_recall_events_keep_their_distinct_facts() {
    let source = source();
    let mut raw = text("om_sticker", "unused", NOW);
    raw["event"]["message"]["message_type"] = "sticker".into();
    raw["event"]["message"]["content"] = json!({"file_key":"file_received"}).to_string().into();
    let message = extract(&source, &raw, NOW, None).unwrap().unwrap();
    assert!(message.has_sticker());
    assert!(!message.has_resources());
    assert!(
        matches!(&message, Message::Text { text, .. } if text == super::super::stickers::DESCRIPTION)
    );
    assert_eq!(
        serde_json::from_value::<Message>(serde_json::to_value(&message).unwrap()).unwrap(),
        message
    );
    let recall = envelope(
        "im.message.recalled_v1",
        "recall_event",
        json!({
            "message_id":"om_original", "chat_id":"oc_native_chat", "recall_type":"group_manager",
            "recall_time":(NOW * 1000).to_string()
        }),
    );
    let message = extract(&source, &recall, NOW, None).unwrap().unwrap();
    assert!(!message.ordinary());
    assert_eq!(message.message_id(), "om_original");
    assert_ne!(
        message.event_id(&source.identity),
        original_id(&source.identity, "om_original")
    );
}
pub(crate) fn text(id: &str, text: &str, now: i64) -> Value {
    envelope(
        "im.message.receive_v1",
        "receive_event",
        json!({"sender":{"sender_type":"user","tenant_key":identity().tenant_key,"sender_id":{"open_id":"ou_human"}},"message":{"message_id":id,"chat_id":"oc_native_chat","chat_type":"p2p","message_type":"text","content":json!({"text":text}).to_string(),"create_time":(now*1000).to_string()}}),
    )
}
pub(crate) fn reaction(id: &str, target: &str, added: bool, now: i64) -> Value {
    envelope(
        if added {
            "im.message.reaction.created_v1"
        } else {
            "im.message.reaction.deleted_v1"
        },
        id,
        json!({"message_id":target,"operator_type":"user","user_id":{"open_id":"ou_human"},"reaction_type":{"emoji_type":"SMILE"},"action_time":(now*1000).to_string()}),
    )
}
#[test]
fn receive_keys_are_message_scoped_reactions_are_deltas_and_edits_are_not_inferred() {
    let source = source();
    let raw = text("om_original", "hello", NOW);
    let first = extract(&source, &raw, NOW, None).unwrap().unwrap();
    let mut retry = raw.clone();
    retry["header"]["event_id"] = "another_delivery".into();
    retry["event"]["message"]["update_time"] = (NOW * 1000 + 10).to_string().into();
    assert_eq!(extract(&source, &retry, NOW, None).unwrap().unwrap(), first);
    for added in [true, false] {
        let raw = reaction("reaction_delivery", "om_original", added, NOW);
        assert!(
            matches!(extract(&source,&raw,NOW,None).unwrap(),Some(Message::Reaction{added:a,..}) if a==added)
        );
    }
    let mut app = reaction("reaction_app", "om_original", true, NOW);
    app["event"]["operator_type"] = "app".into();
    assert!(extract(&source, &app, NOW, None).unwrap().is_none());
    let mut missing = reaction("reaction_anonymous", "om_original", true, NOW);
    missing["event"]["user_id"] = json!({"user_id":"not-an-open-id"});
    assert!(extract(&source, &missing, NOW, None).is_err());
    let mut unknown = raw;
    unknown["header"]["event_type"] = "im.message.updated_v1".into();
    assert!(extract(&source, &unknown, NOW, None).unwrap().is_none());
}
