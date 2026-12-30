use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use serde_json::json;

#[test]
fn request_and_reply_evidence_preserve_their_own_fences_and_payloads() {
    let request = FencedRequest::<_, u32, u32>::new_v4(19, "requested", 21);
    let receipt = FencedReceipt::new(18, "received").with_runtime_status(22);
    assert_eq!(request.request_identity().parts(), (19, &"requested"));
    assert_eq!(receipt.reply_evidence().parts(), (18, &"received"));
}

#[test]
fn envelopes_preserve_the_versioned_json_shapes() {
    #[derive(Debug, PartialEq, Eq, serde::Deserialize)]
    enum Metadata {
        Fixture,
    }

    let mut request = FencedRequest::<_, u32, u32>::new_v4(19, "request", 21);
    request.startup_access_tool = Some(22);
    let receipt = FencedReceipt::new(18, "reply").with_runtime_status(23);
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"authority_fence":19,"request":"request","provenance":21,"startup_access_tool":22}"#
    );
    assert_eq!(
        serde_json::to_string(&receipt).unwrap(),
        r#"{"authority_fence":18,"receipt":"reply","runtime_status":23}"#
    );
    let request: FencedRequest<String, Metadata, Metadata> =
        serde_json::from_value(json!({"authority_fence": 19, "request": "request"})).unwrap();
    let receipt: FencedReceipt<String, Metadata> =
        serde_json::from_value(json!({"authority_fence": 18, "receipt": "reply"})).unwrap();
    assert_eq!(request, FencedRequest::new(19, "request".into()));
    assert_eq!(receipt, FencedReceipt::new(18, "reply".into()));
    assert!(serde_json::from_value::<FencedReceipt<String, u32>>(
        json!({"authority_fence": 18, "receipt": "reply", "extra": 0})
    )
    .is_err());
    assert!(serde_json::from_value::<FencedRequest<String, u32, u32>>(
        json!({"authority_fence": 19, "request": "request", "extra": 0})
    )
    .is_err());
}
