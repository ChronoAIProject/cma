use super::super::test_support::identity;
use super::*;
use cmaeg_core::{channel::NativeLarkReply, ids::RecordId};
use serde_json::json;

fn authority() -> NativeLarkEffectAuthority {
    NativeLarkEffectAuthority {
        reply: NativeLarkReply {
            identity: identity(),
            chat_id: "oc_chat".into(),
            message_id: "om_message".into(),
            thread_id: None,
            mentioned: false,
            revision: "a".repeat(64),
        },
        record_id: RecordId::new("fixture-record").unwrap(),
        target: NativeLarkEffectTarget::Confirmed { editable: true },
        original_sha256: "b".repeat(64),
        authority_sha256: "c".repeat(64),
        observed_at: 1_800_000_000,
        expires_at: 1_800_000_001,
    }
}

fn row(a: &NativeLarkEffectAuthority) -> Value {
    json!({"message_id":a.reply.message_id,"chat_id":a.reply.chat_id,"deleted":false,"msg_type":"post",
        "sender":{"sender_type":"app","id_type":"app_id","id":a.reply.identity.app_id,
            "tenant_key":a.reply.identity.tenant_key}})
}

#[test]
fn message_receipts_bind_sender_destination_thread_and_editable_content() {
    let mut a = authority();
    let original = row(&a);
    assert!(exact_message(&original, &a, true));
    for (pointer, value) in [
        ("/message_id", json!("om_other")),
        ("/chat_id", json!("oc_other")),
        ("/deleted", json!(true)),
        ("/sender/sender_type", json!("user")),
        ("/sender/id_type", json!("open_id")),
        ("/sender/id", json!("cli_other")),
        ("/sender/tenant_key", json!("other_tenant")),
        ("/msg_type", json!("interactive")),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(!exact_message(&changed, &a, true), "{pointer}");
    }
    for (thread, expected) in [
        (json!(""), true),
        (json!(null), false),
        (json!("omt_other"), false),
    ] {
        let mut changed = original.clone();
        changed["thread_id"] = thread;
        assert_eq!(exact_message(&changed, &a, true), expected);
    }
    let mut media = original.clone();
    media["msg_type"] = "image".into();
    assert!(exact_message(&media, &a, false));
    assert!(!exact_message(&media, &a, true));
    a.target = NativeLarkEffectTarget::Received {
        sender_id: "ou_human".into(),
    };
    assert!(!exact_message(&original, &a, false));
    let mut received = original;
    received["sender"]["sender_type"] = "user".into();
    received["sender"]["id_type"] = "open_id".into();
    received["sender"]["id"] = "ou_human".into();
    assert!(exact_message(&received, &a, false));
}

#[test]
fn reactions_confirm_only_the_exact_apps_emoji_and_a_safe_receipt_id() {
    let a = authority();
    let original = json!({"data":{"reaction_id":"reaction_one",
        "operator":{"operator_type":"app","operator_id":a.reply.identity.app_id},
        "reaction_type":{"emoji_type":"SMILE"}}});
    assert_eq!(reaction_id(&original, &a, "SMILE"), Some("reaction_one"));
    assert!(reaction_id(&original, &a, "THUMBSUP").is_none());
    for (pointer, value) in [
        ("/data/reaction_id", json!("../unsafe")),
        ("/data/reaction_id", json!("x".repeat(513))),
        ("/data/operator/operator_type", json!("user")),
        ("/data/operator/operator_id", json!("cli_other")),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(reaction_id(&changed, &a, "SMILE").is_none(), "{pointer}");
    }
}
