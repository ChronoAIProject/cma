use cmaeg_telegram::{
    classify_response,
    files::{parse_file_response, FileError, TelegramFile},
    message::{message_identity, text_body, typing_body},
    Error, ResponseKind,
};
use serde_json::{json, Value};

#[test]
fn sends_and_edits_keep_their_distinct_timeout_and_absent_result_rules() {
    for status in [200, 201, 299] {
        assert_eq!(
            classify_response(status, json!({"ok":true,"result":null}), ResponseKind::Call),
            Ok(Value::Null)
        );
        assert_eq!(
            classify_response(status, json!({"ok":true}), ResponseKind::Call),
            Err(Error::Unconfirmed)
        );
        assert_eq!(
            classify_response(status, json!({"ok":true}), ResponseKind::MediaEdit),
            Ok(Value::Null)
        );
    }
    for kind in [ResponseKind::Call, ResponseKind::MediaEdit] {
        for status in [100, 300, 399, 500, 599] {
            assert_eq!(
                classify_response(status, json!({"ok":true,"result":true}), kind),
                Err(Error::Unconfirmed)
            );
        }
        for status in [400, 401, 404, 499] {
            assert_eq!(
                classify_response(status, json!({"ok":true,"result":true}), kind),
                Err(Error::Rejected)
            );
        }
        for value in [
            json!({}),
            json!({"ok":false}),
            json!({"ok":"true"}),
            json!(true),
        ] {
            assert_eq!(classify_response(200, value, kind), Err(Error::Unconfirmed));
        }
    }
    assert_eq!(
        classify_response(408, json!({}), ResponseKind::Call),
        Err(Error::Rejected)
    );
    assert_eq!(
        classify_response(408, json!({}), ResponseKind::MediaEdit),
        Err(Error::Unconfirmed)
    );
}

#[test]
fn rate_limit_precedes_status_and_success_with_bounded_delay() {
    for kind in [ResponseKind::Call, ResponseKind::MediaEdit] {
        for (delay, expected) in [
            (json!(0), 1),
            (json!(12), 12),
            (json!(3601), 3600),
            (json!(-1), 1),
            (json!("12"), 1),
            (Value::Null, 1),
        ] {
            for (status, code) in [(429, Value::Null), (200, json!(429)), (500, json!(429))] {
                let body = json!({"ok":true,"result":true,"error_code":code,"parameters":{"retry_after":delay}});
                assert_eq!(
                    classify_response(status, body, kind),
                    Err(Error::RateLimited(expected))
                );
            }
        }
    }
}

#[test]
fn file_response_preserves_optional_fields_and_status_specific_refusals() {
    assert_eq!(
        parse_file_response(
            200,
            &json!({"ok":true,"result":{"file_path":"photos/file.jpg","file_size":42}})
        ),
        Ok(TelegramFile {
            file_path: Some("photos/file.jpg".into()),
            file_size: Some(42)
        })
    );
    assert_eq!(
        parse_file_response(200, &json!({"ok":true})),
        Ok(TelegramFile {
            file_path: None,
            file_size: None
        })
    );
    let too_big = json!({"description":"Bad Request: FILE IS TOO BIG"});
    for (status, expected) in [
        (400, FileError::TooLarge),
        (404, FileError::NotFound),
        (429, FileError::RateLimited),
        (500, FileError::Unavailable),
    ] {
        assert_eq!(parse_file_response(status, &too_big), Err(expected));
    }
    assert_eq!(
        parse_file_response(400, &json!({})),
        Err(FileError::NotFound)
    );
    assert_eq!(
        parse_file_response(200, &json!({"ok":false})),
        Err(FileError::Unavailable)
    );
    assert_eq!(
        parse_file_response(201, &json!({"ok":true})),
        Err(FileError::Unavailable)
    );
}

#[test]
fn message_bodies_preserve_literal_text_optional_topics_and_markup() {
    let text = "😀 <b> & _literal_ \\ \"quoted\"";
    let markup =
        json!({"inline_keyboard":[[{"text":"Choose","callback_data":"synthetic-choice"}]]});
    assert_eq!(
        text_body("-42", Some("7"), text, Some(&markup)),
        json!({"chat_id":"-42","message_thread_id":"7","text":text,"reply_markup":markup})
    );
    assert_eq!(
        text_body("42", None, "", None),
        json!({"chat_id":"42","text":""})
    );
    assert_eq!(
        typing_body("-42", Some("7")),
        json!({"chat_id":"-42","message_thread_id":"7","action":"typing"})
    );
    assert_eq!(
        typing_body("42", None),
        json!({"chat_id":"42","action":"typing"})
    );
}

#[test]
fn single_message_receipts_reject_albums_and_ambiguous_topic_identity() {
    let mut value = json!({"chat":{"id":-42},"message_id":800});
    assert_eq!(message_identity(&value, "-42", None), Ok("800".into()));
    assert_eq!(
        message_identity(&value, "-42", Some("7")),
        Err(Error::Unconfirmed)
    );
    value["message_thread_id"] = json!(7);
    assert_eq!(message_identity(&value, "-42", Some("7")), Ok("800".into()));
    assert_eq!(
        message_identity(&value, "-42", None),
        Err(Error::Unconfirmed)
    );
    assert_eq!(
        message_identity(&value, "-43", Some("7")),
        Err(Error::Unconfirmed)
    );
    value["media_group_id"] = Value::Null;
    assert_eq!(
        message_identity(&value, "-42", Some("7")),
        Err(Error::Unconfirmed)
    );
}
