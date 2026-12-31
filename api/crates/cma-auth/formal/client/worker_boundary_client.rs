use cma_auth::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_worker_route(path: &str, classifier: &str, audit: &str, runtime: &str) {
    let matched = worker_route_matches(path, classifier, audit, runtime);
    let reader = worker_route_matches("/read", "/classify", "/audit", "/read");
    let longer = worker_route_matches("/read/extra", "/classify", "/audit", "/read");
    assert((matched <==> (path@ =~= classifier@ || path@ =~= audit@ || path@ =~= runtime@)) && reader && !longer); // checks worker_route_rule with check_worker_route in worker_boundary::worker_routes_match_exact_paths
}

pub fn check_worker_auth_required() {
    let reader = worker_auth_required_code(true);
    let classifier = worker_auth_required_code(false);
    assert(reader@ == "runtime_switch_auth_required"@ && classifier@ == "worker_classifier_auth_required"@); // checks worker_auth_required_rule with check_worker_auth_required in worker_boundary::worker_auth_required_uses_the_route_specific_code
}

pub fn check_worker_ingress(request: &WorkerRequest) {
    use WorkerIngress::*;

    let actual = worker_ingress(request);
    let clean = WorkerRequest { path: "/read", runtime_path: "/read", method: "GET",
        has_query: false, has_cookie: false, has_resource_proof: false, has_proxy_proof: false };
    let wrong_method = WorkerRequest { method: "POST", ..clean };
    let resource = WorkerRequest { has_resource_proof: true, ..clean };
    let gateway = WorkerRequest { path: "/audit", ..wrong_method };
    let query = WorkerRequest { has_query: true, ..gateway };
    let read = worker_ingress(&clean);
    let refused_method = worker_ingress(&wrong_method);
    let refused_proof = worker_ingress(&resource);
    let admitted_gateway = worker_ingress(&gateway);
    let refused_gateway = worker_ingress(&query);
    assert((actual is RuntimeRead ==> request.path@ == request.runtime_path@ && request.method@ == "GET"@ && !request.has_query && !request.has_cookie && !request.has_resource_proof && !request.has_proxy_proof) && read is RuntimeRead && refused_method is RefuseRuntimeRead && refused_proof is RefuseRuntimeRead && admitted_gateway is GatewayWrite && refused_gateway is RefuseGatewayWrite); // checks worker_ingress_rule with worker_boundary_client::check_worker_ingress in worker_boundary::worker_ingress_requires_the_route_method_and_exclusive_credentials
}

pub fn check_worker_verification(received: Result<Result<Option<u64>, ()>, u64>) {
    use WorkerVerification::*;

    let actual = worker_verification(received);
    let accepted = worker_verification::<_, u64>(Ok(Ok(Some(17u64))));
    let refused = worker_verification::<u64, u64>(Ok(Ok(None)));
    let provider = worker_verification::<u64, u64>(Ok(Err(())));
    let timeout = worker_verification::<u64, _>(Err(23u64));
    assert((actual matches Verified(subject) ==> received == Ok(Ok(Some(subject)))) && accepted == Verified(17) && refused is Forbidden && provider is Unavailable && timeout is Unavailable); // checks worker_verification_rule with worker_boundary_client::check_worker_verification in worker_boundary::worker_verification_retains_subject_and_refusal_kind
}

pub fn check_runtime_reader_subject(bound: &str, requested: &str) {
    let exact = runtime_reader_subject_matches("service", "service");
    let other = runtime_reader_subject_matches("service", "Service");
    let actual = runtime_reader_subject_matches(bound, requested);
    assert((actual <==> bound@ == requested@) && exact && !other); // checks runtime_reader_subject_rule with worker_boundary_client::check_runtime_reader_subject in worker_boundary::runtime_reader_requires_the_exact_bound_subject
}

pub fn check_runtime_reader_audience(audience: WorkerAudience, expected: &str) {
    use WorkerAudience::*;

    let actual = runtime_reader_audience_matches(audience, expected);
    let string = runtime_reader_audience_matches(Text("runtime"), "runtime");
    let all_text = [Some("other"), Some("runtime")];
    let mixed_values = [Some("runtime"), None];
    let all_text = all_text.as_slice();
    let mixed_values = mixed_values.as_slice();
    proof {
        reveal_strlit("runtime");
        reveal_strlit("");
        assert(all_text@ =~= seq![Some("other"), Some("runtime")]);
        assert(mixed_values@ =~= seq![Some("runtime"), None]);
        assert forall |i: int| 0 <= i < all_text@.len() implies #[trigger] all_text@[i] is Some by {
            assert(i == 0 || i == 1);
        }
        assert(all_text@[1]->Some_0@ == "runtime"@);
        assert(mixed_values@[1] is None);
    }
    let list = runtime_reader_audience_matches(List(all_text), "runtime");
    let mixed = runtime_reader_audience_matches(List(mixed_values), "runtime");
    let empty = runtime_reader_audience_matches(List(&[]), "runtime");
    let missing = runtime_reader_audience_matches(Missing, "runtime");
    let unconfigured = runtime_reader_audience_matches(Text(""), "");
    assert((actual ==> expected@.len() > 0) && string && list && !mixed && !empty && !missing && !unconfigured); // checks runtime_reader_audience_rule with worker_boundary_client::check_runtime_reader_audience in worker_boundary::runtime_reader_requires_exact_nonempty_audience_and_text_members
}

pub fn check_worker_target(path: &str, audit_path: &str) {
    let actual = worker_target(false, path, audit_path);
    let shared_path = worker_target(true, "/same", "/same");
    let write = worker_target(false, "/same", "/same");
    let other = worker_target(false, "/same/extra", "/same");
    assert((actual is AuditWrite <==> path@ == audit_path@) && shared_path is RuntimeRead && write is AuditWrite && other is Gateway); // checks worker_target_rule with worker_boundary_client::check_worker_target in worker_boundary::worker_target_preserves_runtime_precedence
}

pub fn check_worker_dispatch(target: WorkerTarget, received: Result<Result<Option<u64>, ()>, u64>) {
    let actual = worker_dispatch(target, received);
    let admitted = worker_dispatch::<_, u64>(WorkerTarget::AuditWrite, Ok(Ok(Some(29u64))));
    let forbidden = worker_dispatch::<u64, u64>(WorkerTarget::RuntimeRead, Ok(Ok(None)));
    let unavailable = worker_dispatch::<u64, _>(WorkerTarget::Gateway, Err(19u64));
    assert((actual matches WorkerDispatch::Verified(subject, route) ==> received == Ok(Ok(Some(subject))) && route == target) && admitted == WorkerDispatch::Verified(29u64, WorkerTarget::AuditWrite) && (forbidden matches WorkerDispatch::Forbidden(code) && code@ == "runtime_switch_forbidden"@) && (unavailable matches WorkerDispatch::Unavailable(code) && code@ == "worker_classifier_unavailable"@)); // checks worker_dispatch_rule with worker_boundary_client::check_worker_dispatch in worker_boundary::worker_dispatch_keeps_the_subject_route_and_refusal_code
}

pub fn check_worker_claim_subject() {
    use vstd::string::StringSliceAdditionalSpecFns;

    let nonnull_array = [true];
    let nonnull = nonnull_array.as_slice();
    proof {
        reveal_strlit("worker");
        reveal_strlit(" worker");
        assert("worker".spec_bytes().len() == 6) by (compute);
        assert("worker"@[0] == 'w' && "worker"@.last() == 'r');
        assert(!'w'.is_whitespace() && !'r'.is_whitespace());
        assert(" worker"@[0] == ' ' && ' '.is_whitespace());
        assert(nonnull@ =~= seq![true]);
        assert(!(forall|i: int| 0 <= i < nonnull@.len() ==> !(#[trigger] nonnull@[i]))) by {
            assert(nonnull@[0]);
        };
    }
    let clean = WorkerClaims {
        service: Some(true), token_type: Some("access"), delegation: None,
        restricted_claims: &[], subject: Some("worker"),
    };
    let wrong_type = WorkerClaims { token_type: Some("Access"), ..clean };
    let nonboolean_delegation = WorkerClaims { delegation: Some(None), ..clean };
    let explicit_false = WorkerClaims { delegation: Some(Some(false)), ..clean };
    let with_restriction = WorkerClaims { restricted_claims: nonnull, ..clean };
    let blank_edge = WorkerClaims { subject: Some(" worker"), ..clean };
    let admitted = worker_claim_subject(&clean);
    let wrong_type = worker_claim_subject(&wrong_type);
    let delegated = worker_claim_subject(&nonboolean_delegation);
    let explicit_false = worker_claim_subject(&explicit_false);
    let restricted = worker_claim_subject(&with_restriction);
    proof {
        assert(with_restriction.restricted_claims@.len() == 1);
        assert(with_restriction.restricted_claims@[0]);
    }
    let blank_edge = worker_claim_subject(&blank_edge);
    assert(admitted == Some("worker") && wrong_type is None && delegated is None && explicit_false == Some("worker") && restricted is None && blank_edge is None); // checks worker_claim_subject_rule with worker_boundary_client::check_worker_claim_subject in worker_boundary::worker_claim_requires_exact_undelegated_service_subject
}

pub fn check_worker_provider_binding(requested: &str, observed: &str, expiry: Option<u64>) {
    let result = worker_provider_binding(requested, observed, expiry);
    let current = worker_provider_binding("worker", "worker", Some(17u64));
    let absent = worker_provider_binding("worker", "worker", None::<u64>);
    let other = worker_provider_binding("worker", "Worker", Some(17u64));
    assert((result <==> (expiry is Some && requested@ == observed@)) && current && !absent && !other); // checks worker_provider_binding_rule with worker_boundary_client::check_worker_provider_binding in worker_boundary::worker_provider_requires_exact_subject_and_access_expiry
}

pub fn check_worker_token_budget(bytes: &[u8]) {
    let accepted = worker_token_within_budget(bytes);
    let small = worker_token_within_budget(&[b'a']);
    assert((accepted <==> bytes@.len() <= 16384) && small); // checks worker_token_budget_rule with worker_boundary_client::check_worker_token_budget in worker_boundary::worker_token_budget_uses_the_exact_byte_limit
}

pub fn check_worker_compact_payload(parts: &[&str]) {
    let actual = worker_compact_payload(parts);
    let values = ["head", "middle", "signature"];
    let empty_values = ["head", "", "signature"];
    let values = values.as_slice();
    let empty_values = empty_values.as_slice();
    proof {
        reveal_strlit("head");
        reveal_strlit("middle");
        reveal_strlit("signature");
        reveal_strlit("");
        assert(values@ =~= seq!["head", "middle", "signature"]);
        assert(empty_values@ =~= seq!["head", "", "signature"]);
        assert forall|i: int| 0 <= i < 3 implies (#[trigger] values@[i])@.len() > 0 by {
            assert(i == 0 || i == 1 || i == 2);
        }
        assert(empty_values@[1]@.len() == 0);
    }
    let found = worker_compact_payload(values);
    let empty = worker_compact_payload(empty_values);
    let absent = worker_compact_payload(&[]);
    assert((actual is Some ==> parts@.len() == 3 && actual == Some(parts@[1])) && found == Some("middle") && empty is None && absent is None); // checks worker_compact_payload_rule with worker_boundary_client::check_worker_compact_payload in worker_boundary::worker_compact_payload_requires_three_nonempty_segments
}

pub fn check_worker_provider_action(provider: bool, discovery: Option<Option<&str>>) {
    let actual = worker_provider_action(provider, discovery);
    let discover = worker_provider_action(true, None);
    let verify = worker_provider_action(true, Some(Some("/inspect")));
    let absent = worker_provider_action(true, Some(None));
    let other_mode = worker_provider_action(false, Some(Some("/inspect")));
    assert((actual is Verify ==> provider && (discovery matches Some(endpoint) && endpoint is Some)) && discover is Discover && verify is Verify && absent is Unavailable && other_mode is Unavailable); // checks worker_provider_action_rule with worker_boundary_client::check_worker_provider_action in worker_boundary::worker_provider_requires_introspection_after_discovery
}

pub fn check_worker_provider_response(received: Result<u64, WorkerProviderError>) {
    let actual = worker_provider_response(received);
    let verified = worker_provider_response(Ok(17u64));
    let rejected = worker_provider_response::<u64>(Err(WorkerProviderError::Rejected));
    let failure = worker_provider_response::<u64>(Err(WorkerProviderError::Unavailable));
    assert((actual matches WorkerVerification::Verified(original) ==> received == Ok(original)) && verified == WorkerVerification::Verified(17u64) && rejected is Forbidden && failure is Unavailable); // checks worker_provider_response_rule with worker_boundary_client::check_worker_provider_response in worker_boundary::worker_provider_preserves_success_and_separates_failure
}

}
