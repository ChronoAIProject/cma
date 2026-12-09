use super::*;
use crate::native_lark::test_support::identity;

fn reply() -> NativeLarkReply {
    NativeLarkReply {
        identity: identity(),
        chat_id: "oc_chat".into(),
        message_id: "om_card".into(),
        thread_id: None,
        revision: "fixture".into(),
        mentioned: false,
    }
}
fn card() -> Value {
    json!({"schema":"2.0","config":{"update_multi":true}})
}

#[test]
fn cards_preserve_schema_and_encoded_byte_limits() {
    assert!(check_send(&reply(), &card()).is_ok());
    assert!(patch_body(&card()).unwrap()["content"].is_string());
    for value in [
        json!({}),
        json!({"schema":"2.0","config":{"update_multi":false}}),
        json!({"schema":"1.0","config":{"update_multi":true}}),
    ] {
        assert_eq!(check_send(&reply(), &value), Err(Error::Invalid));
    }
    let mut large = card();
    large["text"] = "x".repeat(28 * 1024).into();
    assert_eq!(check_send(&reply(), &large), Err(Error::Invalid));
    let mut escaped = card();
    escaped["text"] = "\"".repeat(13 * 1024).into();
    assert!(serde_json::to_vec(&escaped).unwrap().len() < 28 * 1024);
    assert_eq!(patch_body(&escaped), Err(Error::Invalid));
    assert!(confirm_patch(&json!({"data":{}})).is_ok());
    for value in [
        json!({}),
        json!({"data":null}),
        json!({"data":[]}),
        json!({"data":{"message_id":"om_card"}}),
    ] {
        assert_eq!(confirm_patch(&value), Err(Error::Unconfirmed));
    }
}

#[test]
fn card_confirmation_requires_one_exact_own_app_message() {
    let reply = reply();
    let row = json!({"message_id":reply.message_id,"chat_id":reply.chat_id,
        "msg_type":"interactive","deleted":false,"sender":{"sender_type":"app",
        "id_type":"app_id","id":reply.identity.app_id,"tenant_key":reply.identity.tenant_key}});
    let valid = json!({"data":{"items":[row.clone()]}});
    assert!(check_message(&valid, &reply).is_ok());
    for (pointer, value) in [
        ("/message_id", json!("om_other")),
        ("/chat_id", json!("oc_other")),
        ("/msg_type", json!("text")),
        ("/deleted", json!(true)),
        ("/sender/sender_type", json!("user")),
        ("/sender/id_type", json!("open_id")),
        ("/sender/id", json!("cli_other")),
        ("/sender/tenant_key", json!("other")),
    ] {
        let mut changed = row.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_eq!(
            check_message(&json!({"data":{"items":[changed]}}), &reply),
            Err(Error::Rejected)
        );
    }
    assert_eq!(
        check_message(&json!({"data":{"items":[]}}), &reply),
        Err(Error::Rejected)
    );
    assert_eq!(
        check_message(&json!({"data":{"items":[row.clone(), row]}}), &reply),
        Err(Error::Rejected)
    );
    let mut null_thread = valid;
    null_thread["data"]["items"][0]["thread_id"] = Value::Null;
    assert_eq!(check_message(&null_thread, &reply), Err(Error::Rejected));
}
