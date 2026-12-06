use super::*;
use crate::native_lark::test_support::identity;

fn reply() -> NativeLarkReply {
    NativeLarkReply {
        identity: identity(),
        chat_id: "oc_chat".into(),
        message_id: "om_original".into(),
        thread_id: None,
        revision: "fixture".into(),
        mentioned: false,
    }
}

#[test]
fn response_errors_preserve_rejection_and_uncertainty() {
    assert!(decode_body(br#"{"code":0}"#).is_ok());
    for bytes in [br#"{"code":1}"#.as_slice(), br#"{"code":-1}"#.as_slice()] {
        assert_eq!(decode_body(bytes), Err(Error::Rejected));
    }
    for bytes in [
        b"".as_slice(),
        b"null",
        br#"{"code":"0"}"#,
        br#"{"code":0.5}"#,
    ] {
        assert_eq!(decode_body(bytes), Err(Error::Unconfirmed));
    }
    assert_eq!(encode_body(None).unwrap(), Vec::<u8>::new());
    assert_eq!(
        encode_body(Some(json!("x".repeat(150 * 1024)))),
        Err(Error::Invalid)
    );
    assert_eq!(check_text(""), Err(Error::Invalid));
    assert!(check_text(&"x".repeat(28 * 1024)).is_ok());
    assert_eq!(check_text(&"x".repeat(28 * 1024 + 1)), Err(Error::Invalid));
    assert_eq!(
        check_text_content(&json!("x".repeat(28 * 1024))),
        Err(Error::Invalid)
    );
}

#[test]
fn tokens_and_bot_identity_preserve_exact_bounds() {
    for length in [16, 4096] {
        assert!(token(&json!({"tenant_access_token":"x".repeat(length),"expire":7200})).is_ok());
    }
    for value in [
        json!({"tenant_access_token":"x".repeat(15),"expire":1}),
        json!({"tenant_access_token":"x".repeat(4097),"expire":1}),
        json!({"tenant_access_token":"x".repeat(16),"expire":0}),
        json!({"tenant_access_token":"x".repeat(16),"expire":7201}),
        json!({"tenant_access_token":"x".repeat(16),"expire":"1"}),
        json!({"tenant_access_token":" ".repeat(16),"expire":1}),
    ] {
        assert!(matches!(token(&value), Err(Error::Unconfirmed)));
    }
    assert!(verify_bot(
        &json!({"bot":{"open_id":identity().bot_open_id}}),
        &identity()
    )
    .is_ok());
    assert_eq!(
        verify_bot(&json!({"bot":{"open_id":"ou_other"}}), &identity()),
        Err(Error::Rejected)
    );
}

#[test]
fn send_envelopes_and_confirmation_preserve_destination_and_thread() {
    let mut reply = reply();
    let content = json!({"text":"hello"});
    let (path, body) = send_request(&reply, "text", &content);
    assert_eq!(path, "/open-apis/im/v1/messages?receive_id_type=chat_id");
    assert_eq!(body["receive_id"], "oc_chat");
    assert_eq!(body["content"], content.to_string());
    let valid = json!({"data":{"message_id":"om_new","chat_id":"oc_chat"}});
    assert_eq!(sent_message(&valid, &reply).unwrap(), "om_new");
    for (field, value) in [
        ("message_id", json!("om_original")),
        ("chat_id", json!("oc_other")),
        ("thread_id", Value::Null),
        ("thread_id", json!(3)),
        ("thread_id", json!("omt_other")),
    ] {
        let mut bad = valid.clone();
        bad["data"][field] = value;
        assert_eq!(sent_message(&bad, &reply), Err(Error::Unconfirmed));
    }
    reply.thread_id = Some("omt_thread".into());
    let (path, body) = send_request(&reply, "text", &content);
    assert_eq!(path, "/open-apis/im/v1/messages/om_original/reply");
    assert_eq!(body["reply_in_thread"], true);
    assert!(body.get("receive_id").is_none());
    assert_eq!(sent_message(&valid, &reply), Err(Error::Unconfirmed));
    let mut threaded = valid;
    threaded["data"]["thread_id"] = "omt_thread".into();
    assert!(sent_message(&threaded, &reply).is_ok());
}
