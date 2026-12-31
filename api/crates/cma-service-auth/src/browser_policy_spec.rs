use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn browser_handle_bytes_rule(handle: &str, bytes: &[u8]) -> bool {
    bytes@ == handle.spec_bytes()
}

pub open spec fn browser_validator_rule(plan: BrowserValidator) -> bool {
    &&& (plan.schema@, plan.bson_type@, plan.object@) == ("$jsonSchema"@, "bsonType"@, "object"@)
    &&& plan.additional_fields.0@ == "additionalProperties"@ && !plan.additional_fields.1
    &&& plan.required.0@ == "required"@
    &&& (plan.required.1@[0]@, plan.required.1@[1]@, plan.required.1@[2]@, plan.required.1@[3]@)
        == ("_id"@, "kind"@, "payload"@, "expires_at"@)
    &&& plan.properties@ == "properties"@
    &&& (plan.id.0@, plan.id.1@) == ("_id"@, "string"@)
    &&& (plan.kind.0@, plan.kind.1@, plan.kind.2@[0]@, plan.kind.2@[1]@)
        == ("kind"@, "enum"@, "transaction"@, "session"@)
    &&& (plan.payload.0@, plan.payload.1@) == ("payload"@, "binData"@)
    &&& (plan.expires.0@, plan.expires.1@) == ("expires_at"@, "date"@)
}

pub open spec fn browser_entropy_rule(
    observed: Result<[u8; 32], ()>,
    result: Result<[u8; 32], AuthError>,
) -> bool {
    match observed {
        Ok(bytes) => result == Ok(bytes),
        Err(()) => result == Err(AuthError::Unavailable),
    }
}

pub open spec fn browser_route_table_rule(result: [(&'static str, BrowserRoute); 4]) -> bool {
    &&& result@[0] == ("/auth/login", BrowserRoute::GetLogin)
    &&& result@[1] == ("/auth/callback", BrowserRoute::GetCallback)
    &&& result@[2] == ("/auth/session", BrowserRoute::GetSession)
    &&& result@[3] == ("/auth/logout", BrowserRoute::PostLogout)
}

pub open spec fn browser_schema_policy_rule(result: BrowserSchemaPolicy) -> bool {
    result.create
        && result.expiration_field == "expires_at"
        && result.expiration_order == 1
        && result.expiration_seconds == 0
}

pub open spec fn browser_location_rule(scheme: &str, supplied_origin: &str, parsed_origin: &str, collection: &str, prefix: &str, landing: &str, result: bool) -> bool {
    result == (scheme@ == "https"@ && supplied_origin@ == parsed_origin@
        && collection@ == "eg_auth_sessions"@ && prefix@ == "/api/event-gateway"@
        && landing@ == "/event-gateway"@)
}

pub open spec fn browser_record_access_rule(kind: BrowserRecordKind, result: (&str, bool)) -> bool {
    match kind {
        BrowserRecordKind::Transaction => result.0@ == "transaction"@ && result.1,
        BrowserRecordKind::Session => result.0@ == "session"@ && !result.1,
    }
}

pub open spec fn browser_store_plan_rule(write: BrowserWrite, result: (BrowserRecordKind, u64)) -> bool {
    match write {
        BrowserWrite::Transaction => result.0 is Transaction && result.1 == 300,
        BrowserWrite::Session(seconds) => result.0 is Session && result.1 == seconds,
    }
}

pub open spec fn browser_revocation_rule(cookie: Option<&str>, result: Option<(&str, &str)>) -> bool {
    match cookie {
        Some(handle) => result is Some && result->Some_0.0@ == handle@ && result->Some_0.1@ == "session"@,
        None => result is None,
    }
}

pub open spec fn cookie_suffix_rule(transaction: bool, suffix: &str) -> bool {
    suffix@ == if transaction { "-login"@ } else { ""@ }
}

pub open spec fn browser_method_rule(method: &str, result: bool) -> bool {
    result == !(method@ == "GET"@ || method@ == "HEAD"@ || method@ == "OPTIONS"@)
}

pub open spec fn browser_header_plan_rule(authorization: Option<&[u8]>, method: &str, plan: BrowserHeaderPlan) -> bool {
    match plan {
        BrowserHeaderPlan::ForwardAuthorization => authorization.is_some(),
        BrowserHeaderPlan::ReadCookie => authorization.is_none() && browser_method_rule(method, false),
        BrowserHeaderPlan::CheckOriginThenReadCookie => authorization.is_none() && browser_method_rule(method, true),
    }
}

pub open spec fn browser_route_rule(path: Seq<u8>, result: bool) -> bool {
    result == (
        (path.len() >= 6 && path.take(6) =~= seq![47u8, 97u8, 117u8, 116u8, 104u8, 47u8])
        || path =~= seq![47u8, 104u8, 101u8, 97u8, 108u8, 116u8, 104u8, 122u8]
        || path =~= seq![47u8, 114u8, 101u8, 97u8, 100u8, 121u8, 122u8]
    )
}

pub open spec fn login_site_rule(site: Option<&str>, result: bool) -> bool {
    result == (site.is_none() || site->Some_0@ != "cross-site"@)
}

pub open spec fn callback_code_rule(bytes: usize, result: bool) -> bool {
    result == (1 <= bytes <= 4096)
}

pub open spec fn callback_state_rule(cookie: Option<&str>, returned: &str, result: bool) -> bool {
    result == (cookie.is_some() && cookie->Some_0@ == returned@)
}

pub open spec fn callback_token_rule(kind: Seq<u8>, bytes: usize, result: bool) -> bool {
    let lower = seq![98u8, 101u8, 97u8, 114u8, 101u8, 114u8];
    let upper = seq![66u8, 69u8, 65u8, 82u8, 69u8, 82u8];
    result == (bytes <= 16384 && kind.len() == 6
        && forall |index: int| 0 <= index < 6 ==> {
            let byte = #[trigger] kind[index];
            byte == lower[index] || byte == upper[index]
        })
}

pub open spec fn browser_ttl_rule(expires_at: u64, now: u64, ttl: u64) -> bool {
    ttl as int == if expires_at <= now { 0 } else if expires_at as int - now > 3600 {
        3600
    } else {
        expires_at as int - now
    }
}

pub open spec fn browser_payload_rule(bytes: usize, result: bool) -> bool {
    result == (bytes >= 12 + 16)
}

pub open spec fn browser_response_rule(received: usize, chunk: usize, result: bool) -> bool {
    result == (received as int + chunk as int <= 65536)
}

pub open spec fn browser_http_success_rule(status: u16, result: bool) -> bool {
    result == (200 <= status <= 299)
}

pub open spec fn browser_status_rule(error: &AuthError, status: u16) -> bool {
    match error {
        AuthError::Unauthenticated => status == 401,
        AuthError::Forbidden => status == 403,
        AuthError::Unavailable | AuthError::Configuration => status == 503,
    }
}

pub open spec fn origin_rule(count: usize, origin: Option<&str>, expected: &str, result: Result<(), AuthError>) -> bool {
    let allowed = count == 1 && origin.is_some() && origin->Some_0@ == expected@;
    result == if allowed { Ok(()) } else { Err(AuthError::Forbidden) }
}

pub open spec fn handle_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 95 || byte == 45
}

pub open spec fn cookie_handle_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 43 && forall |i: int| 0 <= i < bytes.len() ==> handle_byte(#[trigger] bytes[i]))
}

pub open spec fn cookie_selection_rule(values: &[&str], result: Result<Option<&str>, AuthError>) -> bool {
    let usable = values@.len() == 1 && cookie_handle_rule(values@[0].spec_bytes(), true);
    match result {
        Err(AuthError::Unauthenticated) => values@.len() > 1,
        Ok(None) => values@.len() <= 1 && !usable,
        Ok(Some(cookie)) => usable && cookie == values@[0],
        _ => false,
    }
}

}
