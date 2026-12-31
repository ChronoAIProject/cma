use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn auth_counter_rule(value: u64, next: Option<u64>) -> bool {
    match next {
        Some(counter) => counter as int == value as int + 1 && counter <= 9_223_372_036_854_775_807,
        None => value >= 9_223_372_036_854_775_807,
    }
}

pub open spec fn browser_expiry_rule(remaining_nanos: Option<u128>, live: bool) -> bool {
    live == exists |nanos: u128| remaining_nanos == Some(nanos) && nanos > 0
}

pub open spec fn identifier_byte_rule(byte: u8) -> bool {
    (b'A' <= byte <= b'Z') || (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9')
        || byte == b'-' || byte == b'_' || byte == b'.'
}

pub open spec fn identifier_bytes_rule(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> identifier_byte_rule(#[trigger] bytes[i])
}

pub open spec fn provider_key_id_rule(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 256 && identifier_bytes_rule(bytes)
}

pub open spec fn token_byte_rule(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || (b'A' <= byte <= b'F') || (b'a' <= byte <= b'f')
}

pub open spec fn issued_token_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> token_byte_rule(#[trigger] bytes[i])
}

pub open spec fn redirect_byte_rule(byte: u8) -> bool {
    identifier_byte_rule(byte) || byte == b'~'
}

pub open spec fn redirect_segment_rule(bytes: Seq<u8>) -> bool {
    bytes.len() > 0
        && !(bytes =~= seq![b'.'])
        && !(bytes =~= seq![b'.', b'.'])
        && forall |i: int| 0 <= i < bytes.len() ==> redirect_byte_rule(#[trigger] bytes[i])
}

pub open spec fn confirmation_budget_rule(failures: u8, available: bool) -> bool {
    available == (failures <= 4)
}

pub open spec fn worker_permission_rule(
    audit: bool,
    audit_write: bool,
    manage_bindings: bool,
    manage_records: bool,
    allowed: bool,
) -> bool {
    allowed == match (audit, audit_write) {
        (true, false) => false,
        _ => manage_bindings && manage_records,
    }
}

pub open spec fn origin_name_rule(origin: &str, candidate: &String) -> bool {
    candidate@ =~= origin@
}

pub open spec fn browser_origin_rule(
    origin: Option<&str>,
    extra_header: bool,
    configured: &[String],
) -> bool {
    match origin {
        None => false,
        Some(origin) => !extra_header && exists |i: int| #![trigger configured@[i]] 0 <= i < configured@.len()
            && origin_name_rule(origin, &configured@[i]),
    }
}

pub open spec fn bearer_expiry_rule(expiry: Option<(u64, u32)>) -> bool {
    match expiry {
        None => true,
        Some((seconds, nanos)) => 0 < seconds && nanos == 0
            && 1_000 * seconds as int <= 9_223_372_036_854_775_807,
    }
}

pub open spec fn proxy_field_length_rule(length: usize) -> bool {
    1 <= length <= 256
}

pub open spec fn proxy_grant_length_rule(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) -> bool {
    1 <= issuer <= 2048
        && proxy_field_length_rule(service)
        && proxy_field_length_rule(assertion)
        && proxy_field_length_rule(subject)
        && proxy_field_length_rule(incarnation)
}

pub open spec fn agent_key_prefix_rule(value: Seq<u8>) -> bool {
    let original = seq![b'n', b'y', b'x', b'_'];
    let versioned = seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    original.is_prefix_of(value) || versioned.is_prefix_of(value)
}

pub open spec fn browser_login_identity_rule(
    stored_id: &[u8; 32],
    id: &[u8; 32],
    stored_subject: &str,
    subject: &str,
    matches: bool,
) -> bool {
    matches == (stored_id@ =~= id@ && stored_subject@ =~= subject@)
}

pub open spec fn browser_refresh_custody_rule(
    previous: &str,
    observed: &str,
    had_tokens: bool,
    has_tokens: bool,
    current: bool,
) -> bool {
    !current == (!(previous@ =~= observed@) || (had_tokens && !has_tokens))
}

pub open spec fn login_callback_scope_rule(
    allows_actor_links: bool, actor_link_attempt: bool, allowed: bool,
) -> bool {
    !allowed == (actor_link_attempt && !allows_actor_links)
}


pub open spec fn local_key_identifier_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid <==> 1 <= bytes.len() <= 128 && identifier_bytes_rule(bytes)
}

pub open spec fn local_key_name_fields_rule(
    deployment: &str, id: &str, fields: Option<(&str, &str)>,
) -> bool {
    let valid = local_key_identifier_rule(deployment.spec_bytes(), true)
        && local_key_identifier_rule(id.spec_bytes(), true);
    match fields {
        Some((scope, identifier)) => valid && scope@ == deployment@ && identifier@ == id@,
        None => !valid,
    }
}

pub open spec fn local_key_prefix_edges(name: Seq<u8>, deployment: Seq<u8>) -> bool {
    &&& 5 + deployment.len() <= name.len()
    &&& name[0] == b'c' && name[1] == b'm' && name[2] == b'a' && name[3] == b':'
    &&& name[4 + deployment.len() as int] == b':'
}

pub open spec fn local_key_name_prefix_rule(
    name: Seq<u8>, deployment: Seq<u8>, offset: Option<usize>,
) -> bool {
    let matching = local_key_prefix_edges(name, deployment)
        && forall|i: int| 0 <= i < deployment.len() ==> #[trigger] name[i + 4] == deployment[i];
    match offset {
        Some(index) => matching && index == 5 + deployment.len() && index <= name.len(),
        None => !matching,
    }
}


pub open spec fn relay_target_matches_rule(
    expected: Option<(&str, &[u8; 32])>, method: &str, digest: &[u8; 32], accepted: bool,
) -> bool {
    accepted <==> (expected matches Some((bound_method, bound_digest))
        && bound_method@ =~= method@ && bound_digest@ =~= digest@)
}

pub open spec fn relay_ingress_age_rule(elapsed: u128, limit: u128, recent: bool) -> bool {
    !recent <==> limit <= elapsed
}

pub open spec fn relay_peer_remaining_rule(observed: Option<u128>, remaining: Option<u64>) -> bool {
    let live = observed matches Some(nanos) && 1 <= nanos <= 9_000_000_000;
    match remaining {
        Some(nanos) => live && nanos as u128 == observed->Some_0,
        None => !live,
    }
}


pub open spec fn relay_peer_claim_horizon_rule(
    verification: Option<u128>, login: Option<u128>, token: Option<u128>, remaining: Option<u64>,
) -> bool {
    let live = verification matches Some(verified) && login matches Some(browser)
        && token matches Some(durable) && verified > 0 && browser > 0 && durable > 0;
    match remaining {
        None => !live,
        Some(nanos) => {
            let verified = verification->Some_0;
            let browser = login->Some_0;
            let durable = token->Some_0;
            &&& live && nanos > 0
            &&& nanos <= verified && nanos <= browser && nanos <= durable && nanos <= 9_000_000_000
            &&& (nanos == verified || nanos == browser || nanos == durable || nanos == 9_000_000_000)
        },
    }
}


pub open spec fn relay_verification_key_rule(
    requested: &str, current: &RelayVerificationKey, captured: &RelayVerificationKey, accepted: bool,
) -> bool {
    let principal = requested@ =~= captured.subject@ && requested@ =~= current.subject@;
    let credential = current.incarnation@ =~= captured.incarnation@
        && current.generation == captured.generation && current.access@ =~= captured.access@
        && current.expires == captured.expires;
    accepted <==> principal && credential
}


pub open spec fn relay_peer_wire_rule(version: u8, provider: bool, accepted: bool) -> bool {
    !accepted <==> version != 1 || !provider
}

pub open spec fn relay_peer_cookie_rule(
    expected: &[u8; 32], observed: Option<&[u8; 32]>, accepted: bool,
) -> bool {
    accepted <==> (observed matches Some(cookie) && cookie@ =~= expected@)
}


pub open spec fn relay_peer_target_rule(
    bound: Option<(&str, &[u8; 32])>, method: &str, digest: &[u8; 32], accepted: bool,
) -> bool {
    accepted <==> method@ =~= "GET"@ && relay_target_matches_rule(bound, method, digest, true)
}


pub open spec fn relay_credential_text_rule(
    retained: Option<&str>, presented: Option<&str>, accepted: bool,
) -> bool {
    let both_absent = retained is None && presented is None;
    let same_value = retained matches Some(original) && presented matches Some(observed)
        && original@ =~= observed@;
    accepted <==> both_absent || same_value
}

pub open spec fn worker_route_rule(
    path: &str,
    classifier: &str,
    audit: &str,
    runtime: &str,
    matches: bool,
) -> bool {
    matches == (path@ =~= classifier@ || path@ =~= audit@ || path@ =~= runtime@)
}

pub open spec fn worker_auth_required_rule(runtime_reader: bool, code: &str) -> bool {
    &&& (code@ == "runtime_switch_auth_required"@) == runtime_reader
    &&& (code@ == "worker_classifier_auth_required"@) == !runtime_reader
}

pub open spec fn guild_share_assertion_rule(
    asserted_person: bool,
    verified_proxy: bool,
    has_binding: bool,
    eligible: bool,
) -> bool {
    !eligible == (!asserted_person || !verified_proxy || has_binding)
}

pub open spec fn worker_ingress_rule(request: &WorkerRequest, result: WorkerIngress) -> bool {
    let runtime = request.path@ == request.runtime_path@;
    let clean = !request.has_query && !request.has_cookie
        && !request.has_resource_proof && !request.has_proxy_proof;
    &&& (result is RuntimeRead) == (runtime && clean && request.method@ == "GET"@)
    &&& (result is GatewayWrite) == (!runtime && clean && request.method@ == "POST"@)
    &&& (result is RefuseRuntimeRead) == (runtime && (!clean || request.method@ != "GET"@))
    &&& (result is RefuseGatewayWrite) == (!runtime && (!clean || request.method@ != "POST"@))
}

pub open spec fn worker_verification_rule<T, E>(
    received: Result<Result<Option<T>, ()>, E>, result: WorkerVerification<T>,
) -> bool {
    match result {
        WorkerVerification::Verified(subject) => received == Ok(Ok(Some(subject))),
        WorkerVerification::Forbidden => received == Ok(Ok(None)),
        WorkerVerification::Unavailable => received is Err
            || (received matches Ok(read) && read is Err),
    }
}

pub open spec fn worker_target_rule(
    runtime_read: bool, path: &str, audit_path: &str, target: WorkerTarget,
) -> bool {
    match target {
        WorkerTarget::RuntimeRead => runtime_read,
        WorkerTarget::AuditWrite => !runtime_read && path@ == audit_path@,
        WorkerTarget::Gateway => !runtime_read && path@ != audit_path@,
    }
}

pub open spec fn worker_dispatch_rule<T, E>(
    target: WorkerTarget, received: Result<Result<Option<T>, ()>, E>, dispatch: WorkerDispatch<T>,
) -> bool {
    let runtime = target is RuntimeRead;
    match dispatch {
        WorkerDispatch::Verified(subject, actual_target) =>
            received == Ok(Ok(Some(subject))) && actual_target == target,
        WorkerDispatch::Forbidden(code) => received == Ok(Ok(None))
            && code@ == (if runtime { "runtime_switch_forbidden"@ } else { "worker_classifier_forbidden"@ }),
        WorkerDispatch::Unavailable(code) =>
            (received is Err || (received matches Ok(read) && read is Err))
            && code@ == (if runtime { "runtime_switch_unavailable"@ } else { "worker_classifier_unavailable"@ }),
    }
}

pub open spec fn worker_token_budget_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed <==> bytes.len() <= 16384
}

pub open spec fn worker_compact_payload_rule(parts: Seq<&str>, payload: Option<&str>) -> bool {
    let compact = parts.len() == 3 && (forall|i: int| 0 <= i < 3 ==> (#[trigger] parts[i])@.len() > 0);
    &&& (payload is Some) == compact
    &&& payload is Some ==> payload == Some(parts[1])
}

pub open spec fn eligible_worker_subject(claims: &WorkerClaims, subject: &str) -> bool {
    &&& claims.service == Some(true)
    &&& (claims.token_type matches Some(tag) && tag@ == "access"@)
    &&& (claims.delegation is None || claims.delegation == Some(Some(false)))
    &&& (forall|i: int| 0 <= i < claims.restricted_claims@.len() ==>
        !(#[trigger] claims.restricted_claims@[i]))
    &&& claims.subject == Some(subject)
    &&& subject.spec_bytes().len() <= 256
    &&& subject@.len() != 0
    &&& !subject@[0].is_whitespace()
    &&& !subject@.last().is_whitespace()
}

pub open spec fn worker_claim_subject_rule(claims: &WorkerClaims, result: Option<&str>) -> bool {
    let eligible = claims.subject matches Some(subject) && eligible_worker_subject(claims, subject);
    &&& (result is Some) == eligible
    &&& result is Some ==> result == claims.subject
}

pub open spec fn worker_provider_action_rule(
    provider: bool, discovery: Option<Option<&str>>, action: WorkerProviderAction,
) -> bool {
    let introspection = discovery matches Some(endpoint) && endpoint is Some;
    match action {
        WorkerProviderAction::Discover => provider && discovery is None,
        WorkerProviderAction::Verify => provider && introspection,
        WorkerProviderAction::Unavailable => !provider || (discovery is Some && !introspection),
    }
}

pub open spec fn worker_provider_response_rule<T>(
    received: Result<T, WorkerProviderError>, observed: WorkerVerification<T>,
) -> bool {
    match observed {
        WorkerVerification::Verified(original) => received == Ok(original),
        WorkerVerification::Forbidden => received == Err(WorkerProviderError::Rejected),
        WorkerVerification::Unavailable => received == Err(WorkerProviderError::Unavailable),
    }
}

pub open spec fn worker_provider_binding_rule<T>(
    requested: &str, observed: &str, api_expiry: Option<T>, bound: bool,
) -> bool {
    bound <==> (api_expiry is Some && requested@ == observed@)
}

pub open spec fn runtime_reader_subject_rule(bound: &str, requested: &str) -> bool {
    bound@ == requested@
}

pub open spec fn runtime_reader_audience_rule(audience: WorkerAudience, expected: &str) -> bool {
    expected@.len() > 0 && match audience {
        WorkerAudience::Text(aud) => aud@ == expected@,
        WorkerAudience::List(values) =>
            (forall |i: int| 0 <= i < values@.len() ==> values@[i] is Some)
            && (exists |i: int| 0 <= i < values@.len() && values@[i] is Some
                && values@[i]->Some_0@ == expected@),
        WorkerAudience::Missing => false,
    }
}

pub open spec fn creation_refusal_headers_rule(
    enabled: bool,
    method: &str,
    path: &str,
    creation_paths: &[&str],
    name: &'static str,
    value: &'static str,
    headers: Option<CreationRefusalHeaders>,
) -> bool {
    let eligible = enabled && method@ == "POST"@
        && exists |i: int| 0 <= i < creation_paths@.len()
            && (#[trigger] creation_paths@[i])@ =~= path@;
    match headers {
        None => !eligible,
        Some(headers) => eligible && headers.evidence_name@ =~= name@
            && headers.evidence_value@ =~= value@ && headers.cache_control@ == "no-store"@,
    }
}

}
