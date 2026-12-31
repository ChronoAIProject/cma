use cma_conversation_service::relay_public_access_policy::relay_public_refusal_code;

#[test]
fn preserves_the_literal_problem_code_for_each_status() {
    for (status, code) in [
        (400, "invalid_resource_operation"),
        (401, "authentication_required"),
        (403, "resource_forbidden"),
        (404, "resource_not_found"),
        (405, "method_not_allowed"),
        (409, "resource_access_changed"),
        (429, "share_capacity"),
        (503, "resource_access_unavailable"),
        (418, "resource_access_unavailable"),
    ] {
        assert_eq!(relay_public_refusal_code(status), code);
    }
}
