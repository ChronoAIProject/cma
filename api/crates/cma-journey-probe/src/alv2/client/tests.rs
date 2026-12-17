use super::*;
use crate::alv2::evidence::tests::id;

#[test]
fn admission_and_terminal_are_distinct_observations() {
    let request = digest(b"synthetic request");
    let queued =
        br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"queued"}}"#;
    let applied =
        br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"applied"}}"#;
    let operation = id("operation");
    let resource = id("resource");
    let original = OriginalSubmission {
        locator: id("original"),
        operator_ref: id("operator"),
        candidate_commit: Commit::new("a".repeat(40)).unwrap(),
        lane: Lane::LocalCmaV2,
        run_id: id("run"),
        fixture_id: id("fixture"),
        kind: ReceiptKind::SandboxCommand,
        operation_ref: operation.clone(),
        resource_ref: Some(resource.clone()),
        request_sha256: request.clone(),
        admission_response_ref: Artifact {
            path: "admission.json".into(),
            sha256: digest(queued),
            locator: None,
        },
        admission_http_status: 202,
        replica_ref: id("replica"),
        process_ref: id("process"),
    };
    let admitted = Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &request,
        &original,
        202,
        queued,
    )
    .unwrap();
    let committed = Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &request,
        &original,
        200,
        applied,
    )
    .unwrap();
    assert_eq!(admitted.state, ReceiptState::Admitted);
    assert_eq!(committed.state, ReceiptState::Applied);
    assert_eq!(admitted.operation_ref, committed.operation_ref);
    assert_eq!(admitted.request_sha256, committed.request_sha256);
    assert_ne!(admitted.response_sha256, committed.response_sha256);
    assert!(Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&id("another")),
        &request,
        &original,
        200,
        applied
    )
    .is_err());
    assert!(Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &digest(b"another request"),
        &original,
        200,
        applied
    )
    .is_err());
    assert_eq!(committed.original_admission_sha256, digest(queued));
}
