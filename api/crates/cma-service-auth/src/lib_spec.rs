pub use permissions::{allows_permission, permission_result};
pub use evidence::{
    access_evidence_rule, check_access_evidence, check_key_evidence, is_proxy_scope,
    key_evidence_rule, key_identity_matches, matches_key_identity, EvidenceRefusal, KeyClaims,
    KeyIdentity,
};
pub use bearer::{accepts_bearer_header, accepts_token, bearer_header_rule, bearer_token_rule, unique_bearer_suffix, unique_bearer_suffix_rule};
pub use nyx::{auth_refusal, auth_refusal_rule, bearer_admin, bearer_grants, bearer_introspection_rule, bearer_requirement, validate_introspection, Introspection};
pub use service_key::{service_key_admin, service_key_grants, service_key_requirement, service_key_token_classification};
pub use signing_keys::lookup::{completed_key, key_window_open, plan_completed_flight, CompletedFlight, FlightRole, RecheckedCache, lookup_plan, plan_lookup, plan_refresh_publication, refresh_publication_rule, Lookup, RefreshStep};
pub use bounded_text::bounded_text_rule;
pub use bounded_text::bounded_text as check_bounded_text;
pub use browser_policy::{check_origin, cookie_handle_rule, cookie_selection_rule, origin_rule, select_cookie, valid_cookie_handle};
pub use browser_policy::{
    accepts_browser_payload, accepts_callback_code, accepts_callback_token, accepts_response_chunk,
    allows_login_site, browser_location, browser_location_rule, browser_method_rule,
    browser_payload_rule, browser_response_rule, browser_route_rule, browser_status,
    browser_status_rule, browser_ttl, browser_ttl_rule, bypasses_browser_session, callback_code_rule,
    callback_state_rule, callback_token_rule, cookie_suffix, cookie_suffix_rule, login_site_rule,
    matches_callback_state, requires_browser_origin,
};
pub use browser_policy::{
    browser_header_plan, browser_header_plan_rule, browser_http_success, browser_http_success_rule,
    BrowserHeaderPlan,
};
pub use signing_keys::lookup::{
    key_cache_defaults, key_cache_defaults_rule, prepare_refresh, prepared_refresh_rule, KeyCacheDefaults, RefreshStart,
    clear_lost_refresh, endpoint_full, endpoint_referenced, endpoint_full_rule,
    endpoint_referenced_rule, lost_refresh_rule,
};
pub use signing_keys::transport::{
    allows_announced_length, allows_key_body_chunk, connection_source, key_body_failure,
    key_fetch_request, key_fetch_request_rule, key_request_failure, key_response, IoSource, KeyResponse, announced_length_rule,
    body_failure_rule, connection_source_rule, key_body_length_rule, key_response_rule,
    request_failure_rule,
};
pub use nyx::endpoint::{
    accepts_client_credentials, accepts_issuer_url, accepts_resource_url, client_credentials_rule,
    issuer_url_rule, resource_url_rule, UrlFields,
};
pub use browser_policy::{
    browser_entropy, browser_entropy_rule, browser_record_access, browser_record_access_rule,
    browser_revocation, browser_revocation_rule, browser_route_table, browser_route_table_rule,
    browser_schema_policy, browser_schema_policy_rule, browser_store_plan, browser_store_plan_rule,
    browser_handle_bytes, browser_handle_bytes_rule, browser_validator, browser_validator_rule, BrowserValidator,
    BrowserRecordKind, BrowserRoute, BrowserSchemaPolicy, BrowserWrite,
};
pub use session::view::{session_path, session_path_rule, session_view, session_view_rule, SessionView};
pub use signing_keys::http_policy::{
    key_http_policy, key_http_policy_rule, KeyHttpPolicy, KeyTotalTimeout,
};
pub use nyx::{nyx_public_debug_rule, NyxPublicIdentity};

verus! {

pub open spec fn service_slug_rule(service: Service, result: &'static str) -> bool {
    match service {
        Service::EventGateway => result == "cma-event-gateway",
    }
}

pub open spec fn service_permission_prefix_rule(service: Service, result: &'static str) -> bool {
    match service {
        Service::EventGateway => result == "cma-eg",
    }
}

}
