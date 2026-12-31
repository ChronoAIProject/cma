use cma_sandbox_ops::funding::producer_wire::{
    allocation, evidence_acknowledged, identity, parse_allocation, window,
};
use cma_sandbox_ops::funding::{EvidenceRequest, FundingError};
use cma_sandbox_ops::funding_wire_rules::*;
use serde_json::json;

#[test]
fn producer_payload_fits_rule() {
    assert!(producer_payload_fits(524_287, 1));
    assert!(producer_payload_fits(524_288, 0));
    assert!(!producer_payload_fits(524_288, 1));
    assert!(!producer_payload_fits(usize::MAX, 1));
}

#[test]
fn producer_evidence_identity_rule() {
    let request = EvidenceRequest {
        window_id: "window-a".into(),
        owner_id: "owner-a".into(),
        sandbox_id: "sandbox-a".into(),
        runtime_generation: 9,
        intervals: Vec::new(),
    };
    let accepted = json!({
        "evidence_accepted": true,
        "window_id": "window-a",
        "owner_id": "owner-a",
        "sandbox_id": "sandbox-a",
        "runtime_generation": 9,
    });
    assert!(evidence_acknowledged(&accepted, &request));
    for (field, value) in [
        ("evidence_accepted", json!("true")),
        ("window_id", json!("window-b")),
        ("owner_id", serde_json::Value::Null),
        ("sandbox_id", json!("sandbox-b")),
        ("runtime_generation", json!(8)),
        ("runtime_generation", json!(9.0)),
    ] {
        let mut response = accepted.clone();
        response[field] = value;
        assert!(!evidence_acknowledged(&response, &request), "{field}");
    }
}

#[test]
fn producer_refresh_allowed_rule() {
    assert!(producer_refresh_allowed(401));
    assert!(!producer_refresh_allowed(400));
    assert!(!producer_refresh_allowed(403));
    assert!(!producer_refresh_allowed(409));
}

#[test]
fn producer_retry_after_rule() {
    assert_eq!(producer_retry_after(None), 30);
    assert_eq!(producer_retry_after(Some(0)), 1);
    assert_eq!(producer_retry_after(Some(61)), 61);
}

#[test]
fn producer_response_class_rule() {
    use ProducerResponseClass::*;
    let code = Some("billing_provider_unavailable");
    let message = Some("Billing provider unavailable: CMA paid admission is disabled");
    assert_eq!(
        producer_response_class(402, true, code, true, message),
        NotEnrolled
    );
    assert_eq!(
        producer_response_class(402, false, code, true, message),
        DependencyUnavailable
    );
    assert_eq!(
        producer_response_class(402, true, code, false, message),
        DependencyUnavailable
    );
    assert_eq!(
        producer_response_class(402, true, code, true, Some("arbitrary")),
        DependencyUnavailable
    );
    assert_eq!(
        producer_response_class(402, true, None, true, message),
        Unfunded
    );
    assert_eq!(
        producer_response_class(404, false, None, false, None),
        NotFound
    );
    assert_eq!(
        producer_response_class(429, false, None, false, None),
        RateLimited
    );
    assert_eq!(
        producer_response_class(422, false, None, false, None),
        Invalid
    );
    assert_eq!(
        producer_response_class(503, false, None, false, None),
        Retryable
    );
    assert_eq!(
        producer_response_class(299, false, None, false, None),
        Success
    );
}

#[test]
fn producer_identity_rule() {
    let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    assert_eq!(identity(&json!({"key": id}), "key"), Ok(id.into()));
    // The original UUID parser checked the version nibble independently of variant.
    for raw in [
        "aaaaaaaa-aaaa-4aaa-0aaa-aaaaaaaaaaaa",
        "aaaaaaaa-aaaa-4aaa-faaa-aaaaaaaaaaaa",
    ] {
        assert_eq!(identity(&json!({"key": raw}), "key"), Ok(raw.into()));
    }
    for raw in [
        "aaaaaaaaaaaa4aaa8aaaaaaaaaaaaaaa",
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaag",
        "aaaaaaaa-aaaa-4aaa_8aaa-aaaaaaaaaaaa",
    ] {
        assert_eq!(
            identity(&json!({"key":raw}), "key"),
            Err(FundingError::Invalid(
                "producer response has invalid key".into()
            ))
        );
    }
    assert_eq!(
        identity(&json!({"key": id.to_uppercase()}), "key"),
        Err(FundingError::Invalid(
            "producer response has invalid key".into()
        ))
    );
    assert_eq!(
        identity(
            &json!({"key": "aaaaaaaa-aaaa-1aaa-8aaa-aaaaaaaaaaaa"}),
            "key"
        ),
        Err(FundingError::Invalid(
            "producer response has invalid key".into()
        ))
    );
    assert_eq!(
        identity(&json!({}), "key"),
        Err(FundingError::Invalid(
            "producer response missing key".into()
        ))
    );
}

#[test]
fn producer_integer_rule() {
    assert_eq!(
        producer_integer(Some(9_223_372_036_854_775_807)),
        Some(9_223_372_036_854_775_807)
    );
    assert_eq!(producer_integer(Some(9_223_372_036_854_775_808)), None);
    assert_eq!(producer_integer(None), None);
}

#[test]
fn producer_allocation_rule() {
    let value = json!({"cpu_millis":0,"memory_mib":1,"disk_gib":2});
    let parsed = parse_allocation(&value).unwrap();
    assert!(parsed.running);
    assert_eq!(allocation(&parsed), value);
    assert!(
        !parse_allocation(&json!({"cpu_millis":0,"memory_mib":0,"disk_gib":2}))
            .unwrap()
            .running
    );
    assert_eq!(
        parse_allocation(&json!({"cpu_millis":4294967296u64,"memory_mib":1,"disk_gib":2})),
        Err(FundingError::Invalid("producer allocation overflow".into()))
    );
}

#[test]
fn producer_evidence_ack_rule() {
    assert!(producer_evidence_ack(true, true, true, true, true));
    assert!(!producer_evidence_ack(true, true, true, true, false));
    assert!(!producer_evidence_ack(false, true, true, true, true));

    let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let raw = json!({"request_id":id,"quote_id":id,"window_id":id,"owner_id":id,"sandbox_id":"sandbox",
        "runtime_generation":7,"allocation":{"cpu_millis":0,"memory_mib":0,"disk_gib":1},"covered_from":10,
        "covered_until":20,"receipt_extra":{"future_field":true}});
    let receipt = window(raw.clone()).unwrap();
    assert_eq!(receipt.receipt, raw);
    assert_eq!(receipt.runtime_generation, 7);
    assert_eq!(receipt.covered_until, 20);
}

#[test]
fn evidence_page_complete_rule() {
    assert!(evidence_page_complete(false, 0));
    assert!(!evidence_page_complete(true, 9_999));
    assert!(evidence_page_complete(true, 10_000));
    assert!(evidence_page_complete(true, 10_001));
}
