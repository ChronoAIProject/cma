use cma_service_auth::{
    accepts_browser_payload, accepts_callback_code, accepts_callback_token, accepts_response_chunk,
    allows_login_site, browser_entropy, browser_header_plan, browser_http_success, browser_location,
    browser_status, browser_ttl, bypasses_browser_session, cookie_suffix, matches_callback_state,
    requires_browser_origin, AuthError, BrowserHeaderPlan,
    browser_record_access, browser_revocation, browser_route_table, browser_schema_policy,
    browser_store_plan, BrowserRecordKind, BrowserRoute, BrowserWrite,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_browser_handle_bytes(handle: &str) {
    let bytes = cma_service_auth::browser_handle_bytes(handle);
    let fixture = cma_service_auth::browser_handle_bytes("Aé");
    let expected = "Aé".as_bytes();
    assert(bytes@ == handle.spec_bytes() && fixture@ == expected@); // checks browser_handle_bytes_rule as browser-handle-bytes with browser_session::check_browser_handle_bytes in browser_session::browser_logout_deletes_only_the_selected_session_before_clearing
}

pub fn check_browser_entropy(bytes: [u8; 32]) {
    let issued = browser_entropy(Ok(bytes));
    let refused = browser_entropy(Err(()));
    assert(issued == Ok(bytes) && refused == Err(AuthError::Unavailable)); // checks browser_entropy_rule as browser-entropy with browser_session::check_browser_entropy in browser_session::browser_login_issues_distinct_canonical_handles_and_challenges
}

pub fn check_browser_route_table() {
    let routes = browser_route_table();
    let ghost expected = seq![
        ("/auth/login", BrowserRoute::GetLogin),
        ("/auth/callback", BrowserRoute::GetCallback),
        ("/auth/session", BrowserRoute::GetSession),
        ("/auth/logout", BrowserRoute::PostLogout),
    ];
    assert(routes@ =~= expected); // checks browser_route_table_rule as browser-route-table with browser_session::check_browser_route_table in browser_session::browser_routes_bind_only_the_expected_methods
}

pub fn check_browser_validator_schema() {
    let schema = cma_service_auth::browser_validator();
    assert(schema.schema@ == "$jsonSchema"@ && schema.bson_type@ == "bsonType"@ && schema.object@ == "object"@ // checks browser_validator_rule as browser-validator-schema with browser_session::check_browser_validator_schema in browser_session::browser_validator_preserves_the_exact_bson_schema
        && schema.additional_fields.0@ == "additionalProperties"@ && !schema.additional_fields.1
        && schema.required.0@ == "required"@ && schema.required.1@[0]@ == "_id"@
        && schema.required.1@[1]@ == "kind"@ && schema.required.1@[2]@ == "payload"@ && schema.required.1@[3]@ == "expires_at"@
        && schema.properties@ == "properties"@ && schema.id.0@ == "_id"@ && schema.id.1@ == "string"@
        && schema.kind.0@ == "kind"@ && schema.kind.1@ == "enum"@ && schema.kind.2@[0]@ == "transaction"@ && schema.kind.2@[1]@ == "session"@
        && schema.payload.0@ == "payload"@ && schema.payload.1@ == "binData"@
        && schema.expires.0@ == "expires_at"@ && schema.expires.1@ == "date"@);
}

pub fn check_browser_schema_policy() {
    let policy = browser_schema_policy();
    assert(policy.create && policy.expiration_field == "expires_at" && policy.expiration_order == 1 && policy.expiration_seconds == 0); // checks browser_schema_policy_rule as browser-schema-policy with browser_session::check_browser_schema_policy in browser_session::browser_migration_requires_collection_before_exact_expiry_index
}

pub fn check_browser_location() {
    let accepted = browser_location("https", "https://site.test", "https://site.test",
        "eg_auth_sessions", "/api/event-gateway", "/event-gateway");
    assert(accepted); // checks browser_location_rule as browser-location with browser_session::check_browser_location in browser_session::browser_configuration_requires_the_exact_session_location
    let other = browser_location("https", "https://site.test", "https://site.test",
        "other", "/api/event-gateway", "/event-gateway");
    assert(!other);
}

pub fn check_cookie_suffix(transaction: bool) {
    let suffix = cookie_suffix(transaction);
    assert(suffix@ == if transaction { "-login"@ } else { ""@ }); // checks cookie_suffix_rule as browser-cookie-suffix with browser_session::check_cookie_suffix in browser_session::browser_callback_checks_token_response_before_creating_a_session
}

pub fn check_browser_method() {
    let get = requires_browser_origin("GET");
    let head = requires_browser_origin("HEAD");
    let options = requires_browser_origin("OPTIONS");
    let post = requires_browser_origin("POST");
    assert(!get && !head && !options && post); // checks browser_method_rule as browser-method with browser_session::check_browser_method in browser_session::browser_middleware_requires_origin_before_using_a_cookie
}

pub fn check_browser_header_plan() {
    let explicit = browser_header_plan(Some(b""), "POST");
    let read = browser_header_plan(None, "GET");
    let checked = browser_header_plan(None, "POST");
    assert(explicit == BrowserHeaderPlan::ForwardAuthorization && read == BrowserHeaderPlan::ReadCookie && checked == BrowserHeaderPlan::CheckOriginThenReadCookie); // checks browser_header_plan_rule as browser-header-plan with browser_session::check_browser_header_plan in browser_session::browser_middleware_requires_origin_before_using_a_cookie
}

pub fn check_browser_route() {
    let oauth: &[u8] = &[47, 97, 117, 116, 104, 47, 97];
    let prefix_only: &[u8] = &[47, 97, 117, 116, 104];
    let bypass = bypasses_browser_session(oauth);
    let protected = bypasses_browser_session(prefix_only);
    assert(bypass && !protected); // checks browser_route_rule as browser-route with browser_session::check_browser_route in browser_session::browser_middleware_requires_origin_before_using_a_cookie
}

pub fn check_login_site() {
    let cross = allows_login_site(Some("cross-site"));
    let different_case = allows_login_site(Some("Cross-Site"));
    let absent = allows_login_site(None);
    assert(!cross && different_case && absent); // checks login_site_rule as browser-login-site with browser_session::check_login_site in browser_session::browser_login_refuses_cross_site_before_opening_a_transaction
}

pub fn check_callback_code() {
    let empty = accepts_callback_code(0);
    let first = accepts_callback_code(1);
    let last = accepts_callback_code(4096);
    let over = accepts_callback_code(4097);
    assert(!empty && first && last && !over); // checks callback_code_rule as browser-callback-code with browser_session::check_callback_code in browser_session::browser_callback_refuses_invalid_code_or_state_before_consuming
}

pub fn check_callback_state() {
    let same = matches_callback_state(Some("handle"), "handle");
    let wrong = matches_callback_state(Some("other"), "handle");
    let absent = matches_callback_state(None, "");
    assert(same && !wrong && !absent); // checks callback_state_rule as browser-callback-state with browser_session::check_callback_state in browser_session::browser_callback_refuses_invalid_code_or_state_before_consuming
}

pub fn check_callback_token() {
    let mixed_case: &[u8] = &[66, 101, 65, 114, 69, 114];
    let wrong: &[u8] = &[66, 101, 65, 114, 69, 115];
    let accepted = accepts_callback_token(mixed_case, 16384);
    let oversized = accepts_callback_token(mixed_case, 16385);
    let other = accepts_callback_token(wrong, 16384);
    assert(accepted && !oversized && !other); // checks callback_token_rule as browser-callback-token with browser_session::check_callback_token in browser_session::browser_callback_checks_token_response_before_creating_a_session
}

pub fn check_browser_ttl() {
    let expired = browser_ttl(99, 100);
    let equal = browser_ttl(100, 100);
    let one = browser_ttl(101, 100);
    let last = browser_ttl(3699, 100);
    let capped = browser_ttl(u64::MAX, 100);
    assert(expired == 0 && equal == 0 && one == 1 && last == 3599 && capped == 3600); // checks browser_ttl_rule as browser-ttl with browser_session::check_browser_ttl in browser_session::browser_callback_checks_token_response_before_creating_a_session
}

pub fn check_browser_payload() {
    let short = accepts_browser_payload(27);
    let minimum = accepts_browser_payload(28);
    assert(!short && minimum); // checks browser_payload_rule as browser-payload with browser_session::check_browser_payload in browser_session::browser_session_rejects_short_payload_before_opening
}

pub fn check_browser_response() {
    let exact = accepts_response_chunk(65535, 1);
    let over = accepts_response_chunk(65535, 2);
    let huge = accepts_response_chunk(1, usize::MAX);
    assert(exact && !over && !huge); // checks browser_response_rule as browser-response with browser_session::check_browser_response in browser_session::browser_callback_checks_token_response_before_creating_a_session
}

pub fn check_browser_http_success() {
    let before = browser_http_success(199);
    let first = browser_http_success(200);
    let last = browser_http_success(299);
    let redirect = browser_http_success(300);
    assert(!before && first && last && !redirect); // checks browser_http_success_rule as browser-http-success with browser_session::check_browser_http_success in browser_session::browser_callback_checks_token_response_before_creating_a_session
}

pub fn check_browser_status() {
    let unauthenticated = browser_status(&AuthError::Unauthenticated);
    let forbidden = browser_status(&AuthError::Forbidden);
    let unavailable = browser_status(&AuthError::Unavailable);
    let configuration = browser_status(&AuthError::Configuration);
    assert(unauthenticated == 401 && forbidden == 403 && unavailable == 503 && configuration == 503); // checks browser_status_rule as browser-status with browser_session::check_browser_status in authority::browser_logout_requires_one_exact_origin_and_one_cookie
}

pub fn check_record_access() {
    let transaction = browser_record_access(BrowserRecordKind::Transaction);
    let session = browser_record_access(BrowserRecordKind::Session);
    assert(transaction.0@ == "transaction"@ && transaction.1 && session.0@ == "session"@ && !session.1); // checks browser_record_access_rule as browser-record-access with browser_session::check_record_access in browser_session::browser_callback_refuses_invalid_code_or_state_before_consuming
}

pub fn check_store_plan(seconds: u64) {
    let login = browser_store_plan(BrowserWrite::Transaction);
    let session = browser_store_plan(BrowserWrite::Session(seconds));
    let one = browser_store_plan(BrowserWrite::Session(1));
    assert(login.0 is Transaction && login.1 == 300 && session.0 is Session && session.1 == seconds && one.1 == 1); // checks browser_store_plan_rule as browser-store-plan with browser_session::check_store_plan in browser_session::browser_login_stores_the_issued_handle_for_five_minutes
}

pub fn check_revocation(cookie: Option<&str>) {
    let absent = browser_revocation(None);
    let selected = browser_revocation(Some("old"));
    let actual = browser_revocation(cookie);
    assert(absent is None && selected is Some && selected->Some_0.0@ == "old"@ && selected->Some_0.1@ == "session"@); // checks browser_revocation_rule as browser-revocation with browser_session::check_revocation in browser_session::browser_logout_deletes_only_the_selected_session_before_clearing
    assert((actual is Some) == (cookie is Some));
    assert(actual is Some ==> actual->Some_0.0@ == cookie->Some_0@ && actual->Some_0.1@ == "session"@);
}

}
