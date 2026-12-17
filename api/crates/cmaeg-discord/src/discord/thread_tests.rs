use super::{
    thread::{ChannelEvidence, ThreadIdentity},
    GatewayError,
};
use cmaeg_core::activity::{
    Activity, ActivityConversation, ActivityKind, Actor, ActorKind, ConversationKind, SourceKind,
};
use serde_json::{json, Value};

fn metadata(kind: u8) -> Value {
    json!({"id":"100","type":kind,"guild_id":"88","parent_id":"99"})
}
fn dispatch() -> Value {
    json!({"channel_id":"100","guild_id":"88"})
}
fn activity() -> Activity {
    Activity {
        schema_version: 1,
        event_id: "discord:77:800".parse().unwrap(),
        kind: ActivityKind::Message {
            text: "hello".into(),
            attachments: vec![],
            mentions_bot: false,
            reply_to: None,
            quoted_message: None,
            album_id: None,
        },
        actor: Actor {
            id: "42".into(),
            display_name: None,
            kind: ActorKind::Human,
        },
        conversation: ActivityConversation {
            id: "100".into(),
            kind: ConversationKind::Group,
            thread_id: None,
        },
        occurred_at: "2026-10-27T00:00:00Z".into(),
        source: SourceKind::Discord {
            bot_id: "77".into(),
        },
        thread: None,
        routing: None,
    }
}

#[test]
fn thread_evidence_keeps_persisted_shape_and_revalidates_every_read() {
    for kind in 10..=12 {
        let evidence = ChannelEvidence::from_channel(&metadata(kind), &dispatch()).unwrap();
        let saved = serde_json::to_value(&evidence).unwrap();
        assert_eq!(
            saved,
            json!({"status":"verified","channel_id":"100","channel_type":kind,"guild_id":"88","parent_id":"99"})
        );
        let restored: ChannelEvidence = serde_json::from_value(saved.clone()).unwrap();
        let mut activity = activity();
        assert!(restored.apply(&dispatch(), &mut activity));
        assert_eq!(activity.conversation.thread_id.as_deref(), Some("100"));
        for (field, value) in [
            ("channel_id", json!("101")),
            ("guild_id", json!("89")),
            ("parent_id", json!("100")),
            ("channel_type", json!(99)),
        ] {
            let mut invalid = saved.clone();
            invalid[field] = value;
            let invalid: ChannelEvidence = serde_json::from_value(invalid).unwrap();
            assert!(!invalid.apply(&dispatch(), &mut activity));
            assert_eq!(activity.conversation.thread_id.as_deref(), Some("100"));
        }
    }
    assert_eq!(
        serde_json::to_value(ChannelEvidence::Unavailable).unwrap(),
        json!({"status":"unavailable"})
    );
    assert!(!ChannelEvidence::Unavailable.apply(&dispatch(), &mut activity()));
}

#[test]
fn thread_metadata_preserves_protocol_and_authority_errors() {
    for (field, value, expected) in [
        ("id", json!("101"), GatewayError::Authority),
        ("guild_id", json!("89"), GatewayError::Authority),
        ("parent_id", json!("100"), GatewayError::Authority),
        ("parent_id", Value::Null, GatewayError::Protocol),
        ("parent_id", json!("099"), GatewayError::Protocol),
        ("type", json!(256), GatewayError::Protocol),
        ("type", json!(99), GatewayError::Protocol),
    ] {
        let mut value_metadata = metadata(11);
        value_metadata[field] = value;
        assert_eq!(
            ChannelEvidence::from_channel(&value_metadata, &dispatch()).err(),
            Some(expected)
        );
    }
}

#[test]
fn ordinary_channels_ignore_embedded_child_threads_and_bind_admission_kind() {
    let mut raw = dispatch();
    raw["thread"] = metadata(11);
    for kind in [0, 2, 5, 13] {
        let evidence = ChannelEvidence::from_channel(&metadata(kind), &raw).unwrap();
        let mut activity = activity();
        assert!(evidence.apply(&raw, &mut activity));
        assert!(activity.conversation.thread_id.is_none());
        activity.conversation.kind = ConversationKind::Private;
        assert!(!evidence.apply(&raw, &mut activity));
    }
    for (kind, conversation_kind) in [(1, ConversationKind::Private), (3, ConversationKind::Group)]
    {
        let raw = json!({"channel_id":"100"});
        let evidence =
            ChannelEvidence::from_channel(&json!({"id":"100","type":kind}), &raw).unwrap();
        let mut activity = activity();
        activity.conversation.kind = conversation_kind;
        assert!(evidence.apply(&raw, &mut activity));
        assert!(activity.conversation.thread_id.is_none());
    }
}

#[test]
fn component_thread_identity_requires_exact_callback_and_conversation() {
    for kind in 10..=12 {
        let thread = ThreadIdentity::from_channel(&metadata(kind)).unwrap();
        assert_eq!(thread.channel_id(), "100");
        let saved = serde_json::to_value(&thread).unwrap();
        assert_eq!(
            saved,
            json!({"channel_id":"100","channel_type":kind,"guild_id":"88","parent_id":"99"})
        );
        let restored: ThreadIdentity = serde_json::from_value(saved).unwrap();
        assert_eq!(thread, restored);
        let mut conversation = activity().conversation;
        assert!(!thread.matches(&conversation));
        assert!(ThreadIdentity::optional_matches(None, &conversation));
        conversation.thread_id = Some("100".into());
        assert!(thread.matches(&conversation));
        assert!(!ThreadIdentity::optional_matches(None, &conversation));
        assert!(thread.matches_callback(&dispatch()));
        let mut raw = dispatch();
        raw["channel"] = metadata(kind);
        assert!(thread.matches_callback(&raw));
        for pointer in [
            "/channel_id",
            "/guild_id",
            "/channel/type",
            "/channel/guild_id",
            "/channel/parent_id",
        ] {
            let mut changed = raw.clone();
            *changed.pointer_mut(pointer).unwrap() = Value::Null;
            assert!(!thread.matches_callback(&changed));
        }
        conversation.kind = ConversationKind::Private;
        assert!(!thread.matches(&conversation));
    }
    assert!(ThreadIdentity::from_channel(&metadata(0)).is_none());
}
