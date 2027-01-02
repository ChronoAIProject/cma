use cma_api_rest::rest::consent_routes::*;
use vstd::prelude::*;

verus! {

pub fn check_submission_route() {
    let item = submission_route(true, Some("/api/v2/agents/{agent_id}/responses"));
    let body = submission_route(true, Some("/api/v2/responses"));
    assert(body is Conversation);
    assert(item is Agent); // checks submission_route_rule with consent_routes_client::check_submission_route in consent_routes::refused_submissions_select_the_exact_resource
}

pub fn check_review_route() {
    let existing = review_route(ReviewInput::Check { owner: true, reader: true, target: ServiceRequest::Creation { workspace: true, sandbox: false } });
    let empty = review_route(ReviewInput::Selected { count: Some(0) });
    assert(existing is Skip);
    assert(empty is Defaults); // checks review_route_rule with consent_routes_client::check_review_route in consent_routes::new_keys_require_both_owner_and_reader
}

pub fn check_consent_response() {
    let message = consent_response("/api/v1/responses", true, true, false, true, true);
    let create = consent_response("/api/v1/agents", true, true, false, false, false);
    assert(message == ResponseEdit::Extend { separator: Separator::Space, services: false, insert_schema: false });
    assert(create == ResponseEdit::Extend { separator: Separator::PeriodAndSpace, services: true, insert_schema: true }); // checks consent_response_rule with consent_routes_client::check_consent_response in consent_routes::only_creation_conflicts_add_service_instructions
}

}
