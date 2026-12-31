use cma_sandbox_adapter::hosted_sign_in::{from_frame, read, weight};
use serde_json::json;

#[test]
fn notice_keeps_original_code_precedence() {
    let empty = json!({"url":"", "userCode":"", "code":"fallback", "message":"original"});
    let fields = read(Some(&empty)).unwrap();
    assert_eq!(fields.url, "");
    assert_eq!(fields.code, Some(""));
    assert_eq!(fields.message, Some("original"));

    let legacy = json!({"url":"original", "userCode":false, "code":"fallback", "message":null});
    let fields = read(Some(&legacy)).unwrap();
    assert_eq!(fields.url, "original");
    assert_eq!(fields.code, Some("fallback"));
    assert_eq!(fields.message, None);
    assert_eq!(weight(&fields, 2), Some(2 + "original".len() + "fallback".len()));
    assert_eq!(weight(&fields, usize::MAX), None);
    assert!(read(Some(&json!({"url": 12, "code":"ignored"}))).is_none());
    assert!(read(None).is_none());
}

#[test]
fn notice_frame_requires_its_exact_method() {
    let mut frame = json!({"method":"elicitation/create", "params":{"url":"original"}});
    assert_eq!(from_frame(&frame).unwrap().url, "original");
    frame["method"] = json!("elicitation/another");
    assert!(from_frame(&frame).is_none());
    frame["method"] = json!("elicitation/create");
    frame["params"] = json!(null);
    assert!(from_frame(&frame).is_none());
}
