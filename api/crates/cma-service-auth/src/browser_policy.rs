#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_policy_spec.rs");

use crate::AuthError;

/// Projection — Pass the handle's exact UTF-8 bytes to its storage key digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_handle_bytes_rule(handle, result)))]
pub fn browser_handle_bytes(handle: &str) -> &[u8] {
    handle.as_bytes()
}

/// Rule — Retain the full successful entropy buffer and refuse a failed fill.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_entropy_rule(observed, result)))]
pub fn browser_entropy(observed: Result<[u8; 32], ()>) -> Result<[u8; 32], AuthError> {
    match observed {
        Ok(bytes) => Ok(bytes),
        Err(()) => Err(AuthError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BrowserValidator {
    pub schema: &'static str,
    pub bson_type: &'static str,
    pub object: &'static str,
    pub additional_fields: (&'static str, bool),
    pub required: (&'static str, [&'static str; 4]),
    pub properties: &'static str,
    pub id: (&'static str, &'static str),
    pub kind: (&'static str, &'static str, [&'static str; 2]),
    pub payload: (&'static str, &'static str),
    pub expires: (&'static str, &'static str),
}

/// Rule — Frame the exact BSON validation schema used by the browser session store.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_validator_rule(result)))]
pub fn browser_validator() -> BrowserValidator {
    BrowserValidator {
        schema: "$jsonSchema",
        bson_type: "bsonType",
        object: "object",
        additional_fields: ("additionalProperties", false),
        required: ("required", ["_id", "kind", "payload", "expires_at"]),
        properties: "properties",
        id: ("_id", "string"),
        kind: ("kind", "enum", ["transaction", "session"]),
        payload: ("payload", "binData"),
        expires: ("expires_at", "date"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserRoute {
    GetLogin,
    GetCallback,
    GetSession,
    PostLogout,
}

/// Rule — Register the three GET endpoints and the POST logout at their existing paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_route_table_rule(result)))]
pub fn browser_route_table() -> [(&'static str, BrowserRoute); 4] {
    [
        ("/auth/login", BrowserRoute::GetLogin),
        ("/auth/callback", BrowserRoute::GetCallback),
        ("/auth/session", BrowserRoute::GetSession),
        ("/auth/logout", BrowserRoute::PostLogout),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BrowserSchemaPolicy {
    pub create: bool,
    pub expiration_field: &'static str,
    pub expiration_order: i32,
    pub expiration_seconds: u64,
}

/// Rule — Create the collection and index the original expiration field in ascending order with zero offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_schema_policy_rule(result)))]
pub fn browser_schema_policy() -> BrowserSchemaPolicy {
    BrowserSchemaPolicy {
        create: true,
        expiration_field: "expires_at",
        expiration_order: 1,
        expiration_seconds: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_location_rule(scheme, supplied_origin, parsed_origin, collection, prefix, landing, result)))]
pub fn browser_location(
    scheme: &str,
    supplied_origin: &str,
    parsed_origin: &str,
    collection: &str,
    prefix: &str,
    landing: &str,
) -> bool {
    scheme == "https"
        && supplied_origin == parsed_origin
        && collection == "eg_auth_sessions"
        && prefix == "/api/event-gateway"
        && landing == "/event-gateway"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BrowserRecordKind {
    Transaction,
    Session,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserWrite {
    Transaction,
    Session(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_record_access_rule(kind, result)))]
pub fn browser_record_access(kind: BrowserRecordKind) -> (&'static str, bool) {
    match kind {
        BrowserRecordKind::Transaction => ("transaction", true),
        BrowserRecordKind::Session => ("session", false),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_store_plan_rule(write, result)))]
pub fn browser_store_plan(write: BrowserWrite) -> (BrowserRecordKind, u64) {
    match write {
        BrowserWrite::Transaction => (BrowserRecordKind::Transaction, 300),
        BrowserWrite::Session(seconds) => (BrowserRecordKind::Session, seconds),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_revocation_rule(cookie, result)))]
pub fn browser_revocation(cookie: Option<&str>) -> Option<(&str, &'static str)> {
    match cookie {
        Some(handle) => Some((handle, "session")),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cookie_suffix_rule(transaction, result)))]
pub fn cookie_suffix(transaction: bool) -> &'static str {
    if transaction {
        "-login"
    } else {
        ""
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_method_rule(method, result)))]
pub fn requires_browser_origin(method: &str) -> bool {
    method != "GET" && method != "HEAD" && method != "OPTIONS"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserHeaderPlan {
    ForwardAuthorization,
    ReadCookie,
    CheckOriginThenReadCookie,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_header_plan_rule(authorization, method, result)))]
pub fn browser_header_plan(authorization: Option<&[u8]>, method: &str) -> BrowserHeaderPlan {
    if authorization.is_some() {
        BrowserHeaderPlan::ForwardAuthorization
    } else if requires_browser_origin(method) {
        BrowserHeaderPlan::CheckOriginThenReadCookie
    } else {
        BrowserHeaderPlan::ReadCookie
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_route_rule(path@, result)))]
pub fn bypasses_browser_session(path: &[u8]) -> bool {
    (path.len() >= 6
        && path[0] == b'/'
        && path[1] == b'a'
        && path[2] == b'u'
        && path[3] == b't'
        && path[4] == b'h'
        && path[5] == b'/')
        || (path.len() == 8
            && path[0] == b'/'
            && path[1] == b'h'
            && path[2] == b'e'
            && path[3] == b'a'
            && path[4] == b'l'
            && path[5] == b't'
            && path[6] == b'h'
            && path[7] == b'z')
        || (path.len() == 7
            && path[0] == b'/'
            && path[1] == b'r'
            && path[2] == b'e'
            && path[3] == b'a'
            && path[4] == b'd'
            && path[5] == b'y'
            && path[6] == b'z')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_site_rule(site, result)))]
pub fn allows_login_site(site: Option<&str>) -> bool {
    !matches!(site, Some(value) if value == "cross-site")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures callback_code_rule(bytes, result)))]
pub fn accepts_callback_code(bytes: usize) -> bool {
    bytes != 0 && bytes <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures callback_state_rule(cookie, returned, result)))]
pub fn matches_callback_state(cookie: Option<&str>, returned: &str) -> bool {
    matches!(cookie, Some(handle) if handle == returned)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures callback_token_rule(kind@, bytes, result)))]
pub fn accepts_callback_token(kind: &[u8], bytes: usize) -> bool {
    bytes <= 16_384
        && kind.len() == 6
        && matches!(kind[0], b'b' | b'B')
        && matches!(kind[1], b'e' | b'E')
        && matches!(kind[2], b'a' | b'A')
        && matches!(kind[3], b'r' | b'R')
        && matches!(kind[4], b'e' | b'E')
        && matches!(kind[5], b'r' | b'R')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_ttl_rule(expires_at, now, result)))]
pub fn browser_ttl(expires_at: u64, now: u64) -> u64 {
    expires_at.saturating_sub(now).min(3600)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_payload_rule(bytes, result)))]
pub fn accepts_browser_payload(bytes: usize) -> bool {
    bytes >= 28
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_response_rule(received, chunk, result)))]
pub fn accepts_response_chunk(received: usize, chunk: usize) -> bool {
    received <= 65_536 && chunk <= 65_536 - received
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_http_success_rule(status, result)))]
pub fn browser_http_success(status: u16) -> bool {
    (200..300).contains(&status)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_status_rule(error, result)))]
pub fn browser_status(error: &AuthError) -> u16 {
    match error {
        AuthError::Unauthenticated => 401,
        AuthError::Forbidden => 403,
        AuthError::Unavailable | AuthError::Configuration => 503,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_rule(count, origin, expected, result)))]
pub fn check_origin(count: usize, origin: Option<&str>, expected: &str) -> Result<(), AuthError> {
    if count == 1 && matches!(origin, Some(actual) if actual == expected) {
        Ok(())
    } else {
        Err(AuthError::Forbidden)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cookie_handle_rule(input.spec_bytes(), result)))]
pub fn valid_cookie_handle(input: &str) -> bool {
    let bytes = input.as_bytes();
    bytes.len() == 43 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == handle_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cookie_selection_rule(values, result)))]
pub fn select_cookie<'a>(values: &[&'a str]) -> Result<Option<&'a str>, AuthError> {
    if values.len() > 1 {
        Err(AuthError::Unauthenticated)
    } else if values.len() == 1 && valid_cookie_handle(values[0]) {
        Ok(Some(values[0]))
    } else {
        Ok(None)
    }
}
