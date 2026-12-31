use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn consent_prefix_selection(
    clients: Seq<&str>, configured: &str, end: int, selected: Option<usize>,
) -> bool {
    &&& 0 <= end <= clients.len()
    &&& selected is Some ==> 0 <= selected->Some_0 < end
    &&& forall|i: int| 0 <= i < end ==>
        ((#[trigger] clients[i])@ == configured@)
            == (selected is Some && selected->Some_0 as int == i)
}

pub open spec fn client_consent_rule(
    clients: &[&str], configured: &str, result: ClientConsent,
) -> bool {
    match result {
        ClientConsent::Absent => consent_prefix_selection(clients@, configured, clients@.len() as int, None),
        ClientConsent::Selected(i) => consent_prefix_selection(clients@, configured, clients@.len() as int, Some(i)),
        ClientConsent::Ambiguous { first, second } =>
            second < clients@.len()
                && consent_prefix_selection(clients@, configured, second as int, Some(first))
                && clients@[second as int]@ == configured@,
    }
}

pub open spec fn consent_expiry_rule(expiry: ConsentExpiry, now: u64, result: Option<bool>) -> bool {
    result == match expiry {
        ConsentExpiry::Omitted => Some(true),
        ConsentExpiry::Parsed(deadline) => Some(now < deadline),
        ConsentExpiry::Malformed => None,
    }
}


pub open spec fn consent_list_membership(values: &[&str], expected: &str) -> bool {
    exists |i: int| 0 <= i < values@.len() && (#[trigger] values@[i])@ == expected@
}

pub open spec fn consent_scope_is_admitted(scope: Option<&LiveConsentScope>) -> bool {
    match scope {
        Some(scope) => !scope.legacy_unrestricted && consent_list_membership(scope.scope_words, "proxy"),
        None => true,
    }
}

pub open spec fn missing_consent_service(scope: Option<&LiveConsentScope>, service: &str) -> bool {
    match scope {
        Some(scope) => !scope.allow_all_services && !consent_list_membership(scope.allowed_service_ids, service),
        None => true,
    }
}

pub open spec fn consent_service_mask_prefix(
    scope: Option<&LiveConsentScope>, provider_ids: Seq<&str>, result: Seq<bool>,
) -> bool {
    &&& result.len() <= provider_ids.len()
    &&& forall |i: int| 0 <= i < result.len() ==>
        result[i] == missing_consent_service(scope, #[trigger] provider_ids[i])
}

pub open spec fn consent_service_mask_rule(
    scope: Option<&LiveConsentScope>, provider_ids: &[&str], result: &Option<Vec<bool>>,
) -> bool {
    match result {
        None => !consent_scope_is_admitted(scope),
        Some(mask) => consent_scope_is_admitted(scope)
            && mask@.len() == provider_ids@.len()
            && consent_service_mask_prefix(scope, provider_ids@, mask@),
    }
}


pub open spec fn consent_http_rule(status: u16) -> ConsentHttp {
    if 200 <= status < 300 {
        ConsentHttp::Listing
    } else if status == 403 {
        ConsentHttp::InspectForbidden
    } else {
        ConsentHttp::Unavailable
    }
}

pub open spec fn consent_unsupported_client_rule(
    error: Option<&str>, code: Option<u64>, reason: Option<&str>, credential: Option<&str>,
) -> bool {
    &&& error is Some && error->Some_0@ == "forbidden"@
    &&& code == Some(1002)
    &&& reason is Some && reason->Some_0@ == "credential_type_unsupported"@
    &&& credential is Some && credential->Some_0@ == "oauth_client"@
}


pub open spec fn consent_json_status_rule(status: u16) -> bool {
    200 <= status < 300
}

pub open spec fn consent_body_budget_rule(buffered: usize, chunk: usize) -> bool {
    buffered as int + chunk as int <= 1_048_576
}


pub open spec fn retirement_fields_rule(
    id: Option<&str>,
    granted_at: Option<&str>,
    legacy: bool,
    result: Option<(&str, &str)>,
) -> bool {
    result == match (id, granted_at) {
        (Some(id), Some(granted_at)) if !legacy => Some((id, granted_at)),
        _ => None,
    }
}

pub open spec fn retirement_millis_rule(parsed: Option<i64>, result: Option<u64>) -> bool {
    match (parsed, result) {
        (Some(parsed), Some(millis)) => parsed > 0 && millis as int == parsed as int,
        (Some(parsed), None) => parsed <= 0,
        (None, None) => true,
        _ => false,
    }
}


pub open spec fn confirmed_grant_payload_rule(
    header: Option<&str>,
    payload: Option<&str>,
    signature: Option<&str>,
    extra: Option<&str>,
    result: Option<&str>,
) -> bool {
    result == match (header, payload, signature, extra) {
        (Some(header), Some(payload), Some(signature), None)
            if header.spec_bytes().len() > 0 && signature.spec_bytes().len() > 0 && payload.spec_bytes().len() <= 65_536 =>
                Some(payload),
        _ => None,
    }
}

pub open spec fn bounded_grant_rule<Id, Resource>(
    ids: Option<&[Id]>,
    resources: Option<&[Resource]>,
    result: Option<(&[Id], &[Resource])>,
) -> bool {
    result == match (ids, resources) {
        (Some(ids), Some(resources)) if ids@.len() <= 1024 && resources@.len() <= 1024 =>
            Some((ids, resources)),
        _ => None,
    }
}

pub open spec fn confirmed_service_rule(
    service: Option<u128>, resource: &str, ids: &[u128], resources: &[&str],
) -> bool {
    (exists |i: int| 0 <= i < ids@.len() && service == Some(#[trigger] ids@[i]))
        && consent_list_membership(resources, resource)
}

pub open spec fn consent_for_services_rule<T>(read: &ConsentRead<T>) -> Option<&T> {
    match read {
        ConsentRead::Available(Some(consent)) => Some(consent),
        _ => None,
    }
}

pub open spec fn incremental_consent_scope_rule<'a>(observed: &ConsentRead<(&'a str, bool)>) -> Option<&'a str> {
    match observed {
        ConsentRead::UnsupportedCredential => Some("proxy"),
        ConsentRead::Available(Some((scopes, true))) => Some(*scopes),
        _ => None,
    }
}

pub open spec fn consent_fields_rule(ids: &[Option<u128>], scope: &str) -> bool {
    &&& forall |i: int| 0 <= i < ids@.len() ==> (#[trigger] ids@[i]) is Some
    &&& exists |i: int| 0 <= i < scope@.len() && !(#[trigger] scope@[i]).is_whitespace()
}

pub open spec fn provider_url_rule(url: &ProviderUrl, expected: &str) -> bool {
    &&& url.origin@ != "null"@ && url.origin@ == expected@
    &&& url.username@.len() == 0
    &&& url.password is None
    &&& url.query is None
    &&& url.fragment is None
}

pub open spec fn provider_issuer_rule(reported: Option<&str>, expected: &str) -> bool {
    reported is Some && reported->Some_0@ == expected@
}

pub open spec fn consent_redirect_rule(scheme: &str, path: &str, url: &ProviderUrl, origins: &[&str]) -> bool {
    &&& scheme@ == "https"@
    &&& path@ == "/auth/service-authorization/callback"@
    &&& provider_url_rule(url, url.origin)
    &&& consent_list_membership(origins, url.origin)
}

pub open spec fn introspection_identity_rule(
    active: bool, reported_subject: Option<&str>, subject: &str, reported_client: Option<&str>,
    client: &str, kind: Option<&str>, issuer: Option<&str>, expected_issuer: &str,
) -> bool {
    &&& active
    &&& reported_subject is Some && reported_subject->Some_0@ == subject@
    &&& reported_client is Some ==> reported_client->Some_0@ == client@
    &&& kind is Some && kind->Some_0@ == "access"@
    &&& issuer is Some && issuer->Some_0@ == expected_issuer@
}

pub open spec fn introspection_expiry_rule(expiry: Option<u64>, now: Option<u64>) -> bool {
    expiry is Some && now is Some && now->Some_0 < expiry->Some_0
}

pub open spec fn service_key_matches(row: ProviderServiceKey, requested: &str) -> bool {
    row.id@ == requested@ || row.slug@ == requested@
}

pub open spec fn service_selection_prefix(
    rows: Seq<ProviderServiceKey>, requested: &str, end: int, selected: Option<usize>,
) -> bool {
    &&& 0 <= end <= rows.len()
    &&& selected is Some ==> 0 <= selected->Some_0 < end
    &&& forall |i: int| 0 <= i < end ==>
        service_key_matches(#[trigger] rows[i], requested) == (selected == Some(i as usize))
}

pub open spec fn provider_service_selection_rule(
    rows: &[ProviderServiceKey], requested: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => service_selection_prefix(rows@, requested, rows@.len() as int, Some(index)),
        None => (forall |i: int| 0 <= i < rows@.len() ==> !service_key_matches(#[trigger] rows@[i], requested))
            || (exists |i: int, j: int| 0 <= i < j < rows@.len()
                && service_key_matches(#[trigger] rows@[i], requested)
                && service_key_matches(#[trigger] rows@[j], requested)),
    }
}

pub open spec fn provider_slug_byte(byte: u8) -> bool {
    97 <= byte <= 122 || 65 <= byte <= 90 || 48 <= byte <= 57 || byte == 45 || byte == 95
}

pub open spec fn provider_service_route_rule(
    active: bool, organization_allowed: Option<bool>, provider_id: Option<u128>, url: &ProviderUrl, origin: &str,
    slug: &str, resource: &str,
) -> bool {
    &&& active && organization_allowed != Some(false) && provider_id is Some
    &&& provider_url_rule(url, origin)
    &&& slug.spec_bytes().len() > 0
    &&& forall |i: int| 0 <= i < slug.spec_bytes().len() ==> provider_slug_byte(#[trigger] slug.spec_bytes()[i])
    &&& proxy_resource_rule(resource.spec_bytes(), origin.spec_bytes(), slug.spec_bytes())
}

pub open spec fn proxy_resource_byte(origin: Seq<u8>, slug: Seq<u8>, index: int) -> u8 {
    let middle = b"/api/v1/proxy/s/"@;
    if index < origin.len() {
        origin[index]
    } else if index < origin.len() + middle.len() {
        middle[index - origin.len()]
    } else {
        slug[index - origin.len() - middle.len()]
    }
}

pub open spec fn proxy_resource_rule(resource: Seq<u8>, origin: Seq<u8>, slug: Seq<u8>) -> bool {
    &&& resource.len() == origin.len() + b"/api/v1/proxy/s/"@.len() + slug.len()
    &&& forall |i: int| 0 <= i < resource.len() ==>
        #[trigger] resource[i] == proxy_resource_byte(origin, slug, i)
}

}
