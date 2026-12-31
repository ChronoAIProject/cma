use cma_auth::rules::{worker_auth_required_code, worker_route_matches};

#[test]
fn worker_routes_match_exact_paths() {
    for path in ["/classify", "/audit", "/read"] {
        assert!(worker_route_matches(path, "/classify", "/audit", "/read"));
    }
    for path in ["", "/read/", "/Audit"] {
        assert!(!worker_route_matches(path, "/classify", "/audit", "/read"));
    }
}

#[test]
fn worker_auth_required_uses_the_route_specific_code() {
    assert_eq!(
        worker_auth_required_code(true),
        "runtime_switch_auth_required"
    );
    assert_eq!(
        worker_auth_required_code(false),
        "worker_classifier_auth_required"
    );
}

#[test]
fn worker_ingress_requires_the_route_method_and_exclusive_credentials() {
    use cma_auth::rules::{worker_ingress, WorkerIngress::*, WorkerRequest};

    let clean = WorkerRequest {
        path: "/read",
        runtime_path: "/read",
        method: "GET",
        has_query: false,
        has_cookie: false,
        has_resource_proof: false,
        has_proxy_proof: false,
    };
    assert_eq!(worker_ingress(&clean), RuntimeRead);
    for denied in [
        WorkerRequest { method: "POST", ..clean },
        WorkerRequest { has_query: true, ..clean },
        WorkerRequest { has_cookie: true, ..clean },
        WorkerRequest { has_resource_proof: true, ..clean },
        WorkerRequest { has_proxy_proof: true, ..clean },
    ] {
        assert_eq!(worker_ingress(&denied), RefuseRuntimeRead);
    }
    let gateway = WorkerRequest { path: "/audit", method: "POST", ..clean };
    assert_eq!(worker_ingress(&gateway), GatewayWrite);
    assert_eq!(worker_ingress(&WorkerRequest { method: "GET", ..gateway }), RefuseGatewayWrite);
}

#[test]
fn worker_verification_retains_subject_and_refusal_kind() {
    use cma_auth::rules::{worker_verification, WorkerVerification::*};

    assert_eq!(worker_verification::<_, u64>(Ok(Ok(Some(17u64)))), Verified(17));
    assert_eq!(worker_verification::<u64, u64>(Ok(Ok(None))), Forbidden);
    assert_eq!(worker_verification::<u64, u64>(Ok(Err(()))), Unavailable);
    assert_eq!(worker_verification::<u64, _>(Err(23u64)), Unavailable);
}

#[test]
fn runtime_reader_requires_the_exact_bound_subject() {
    use cma_auth::rules::runtime_reader_subject_matches;

    assert!(runtime_reader_subject_matches("service", "service"));
    assert!(!runtime_reader_subject_matches("service", "Service"));
}

#[test]
fn runtime_reader_requires_exact_nonempty_audience_and_text_members() {
    use cma_auth::rules::{runtime_reader_audience_matches, WorkerAudience::*};

    assert!(runtime_reader_audience_matches(Text("runtime"), "runtime"));
    assert!(runtime_reader_audience_matches(
        List(&[Some("other"), Some("runtime")]), "runtime"
    ));
    assert!(!runtime_reader_audience_matches(
        List(&[Some("runtime"), None]), "runtime"
    ));
    assert!(!runtime_reader_audience_matches(Text("Runtime"), "runtime"));
    assert!(!runtime_reader_audience_matches(List(&[]), "runtime"));
    assert!(!runtime_reader_audience_matches(Missing, "runtime"));
    assert!(!runtime_reader_audience_matches(Text(""), ""));
}

#[test]
fn worker_target_preserves_runtime_precedence() {
    use cma_auth::rules::{worker_target, WorkerTarget::*};

    assert_eq!(worker_target(true, "/same", "/same"), RuntimeRead);
    assert_eq!(worker_target(false, "/same", "/same"), AuditWrite);
    assert_eq!(worker_target(false, "/same/extra", "/same"), Gateway);
}

#[test]
fn worker_dispatch_keeps_the_subject_route_and_refusal_code() {
    use cma_auth::rules::{worker_dispatch, WorkerDispatch::*, WorkerTarget::*};

    assert_eq!(
        worker_dispatch::<_, u64>(AuditWrite, Ok(Ok(Some(29u64)))),
        Verified(29, AuditWrite)
    );
    assert_eq!(
        worker_dispatch::<u64, u64>(RuntimeRead, Ok(Ok(None))),
        Forbidden("runtime_switch_forbidden")
    );
    assert_eq!(
        worker_dispatch::<u64, u64>(AuditWrite, Ok(Ok(None))),
        Forbidden("worker_classifier_forbidden")
    );
    assert_eq!(
        worker_dispatch::<u64, _>(Gateway, Err(19u64)),
        Unavailable("worker_classifier_unavailable")
    );
    assert_eq!(
        worker_dispatch::<u64, u64>(RuntimeRead, Ok(Err(()))),
        Unavailable("runtime_switch_unavailable")
    );
}

#[test]
fn worker_claim_requires_exact_undelegated_service_subject() {
    use cma_auth::rules::{worker_claim_subject, WorkerClaims};

    let clean = WorkerClaims {
        service: Some(true),
        token_type: Some("access"),
        delegation: None,
        restricted_claims: &[false; 10],
        subject: Some("worker"),
    };
    let full = "é".repeat(128);
    let too_long = "é".repeat(129);
    for (input, expected) in [
        (Some("worker"), Some("worker")),
        (Some("work er"), Some("work er")),
        (Some(""), None),
        (Some("\u{2003}worker"), None),
        (Some("worker\u{a0}"), None),
        (Some(full.as_str()), Some(full.as_str())),
        (Some(too_long.as_str()), None),
        (None, None),
    ] {
        assert_eq!(
            worker_claim_subject(&WorkerClaims { subject: input, ..clean }),
            expected
        );
    }
    for delegation in [Some(None), Some(Some(true))] {
        assert_eq!(worker_claim_subject(&WorkerClaims { delegation, ..clean }), None);
    }
    assert_eq!(
        worker_claim_subject(&WorkerClaims { delegation: Some(Some(false)), ..clean }),
        Some("worker")
    );
    assert_eq!(worker_claim_subject(&WorkerClaims { service: None, ..clean }), None);
    assert_eq!(
        worker_claim_subject(&WorkerClaims { token_type: Some("Access"), ..clean }),
        None
    );
    assert_eq!(
        worker_claim_subject(&WorkerClaims { restricted_claims: &[false, true], ..clean }),
        None
    );
}

#[test]
fn worker_provider_requires_exact_subject_and_access_expiry() {
    use cma_auth::rules::worker_provider_binding;

    assert!(worker_provider_binding("worker", "worker", Some(17)));
    assert!(!worker_provider_binding("worker", "Worker", Some(17)));
    assert!(!worker_provider_binding("worker", "worker", None::<u64>));
}

#[test]
fn worker_token_budget_uses_the_exact_byte_limit() {
    use cma_auth::rules::worker_token_within_budget;

    assert!(worker_token_within_budget(&[b'a'; 16_383]));
    assert!(worker_token_within_budget(&[b'a'; 16_384]));
    assert!(!worker_token_within_budget(&[b'a'; 16_385]));
}

#[test]
fn worker_compact_payload_requires_three_nonempty_segments() {
    use cma_auth::rules::worker_compact_payload;

    assert_eq!(worker_compact_payload(&["head", "middle", "signature"]), Some("middle"));
    for parts in [
        &["head", "middle"][..],
        &["head", "middle", "signature", "other"][..],
        &["", "middle", "signature"][..],
        &["head", "", "signature"][..],
        &["head", "middle", ""][..],
    ] {
        assert_eq!(worker_compact_payload(parts), None);
    }
}

#[test]
fn worker_provider_requires_introspection_after_discovery() {
    use cma_auth::rules::{worker_provider_action, WorkerProviderAction::*};

    assert_eq!(worker_provider_action(true, None), Discover);
    assert_eq!(worker_provider_action(false, None), Unavailable);
    assert_eq!(worker_provider_action(true, Some(Some("/inspect"))), Verify);
    assert_eq!(worker_provider_action(true, Some(Some(""))), Verify);
    assert_eq!(worker_provider_action(true, Some(None)), Unavailable);
    assert_eq!(worker_provider_action(false, Some(Some("/inspect"))), Unavailable);
}

#[test]
fn worker_provider_preserves_success_and_separates_failure() {
    use cma_auth::rules::{worker_provider_response, WorkerProviderError, WorkerVerification};

    let observed = String::from("verified");
    assert_eq!(
        worker_provider_response(Ok(observed.clone())),
        WorkerVerification::Verified(observed)
    );
    assert_eq!(
        worker_provider_response::<String>(Err(WorkerProviderError::Rejected)),
        WorkerVerification::Forbidden
    );
    assert_eq!(
        worker_provider_response::<String>(Err(WorkerProviderError::Unavailable)),
        WorkerVerification::Unavailable
    );
}
