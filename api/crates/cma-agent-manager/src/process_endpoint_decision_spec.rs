verus! {

pub open spec fn clean_endpoint(parts: &EndpointParts<'_>) -> bool {
    parts.username@.len() == 0 && !parts.password_present && !parts.query_present
        && !parts.fragment_present
}

pub open spec fn process_https_endpoint_rule(parts: &EndpointParts<'_>, valid: bool) -> bool {
    valid == (clean_endpoint(parts) && parts.host.is_some() && parts.scheme@ == "https"@)
}

pub open spec fn oauth_resource_endpoint_rule(parts: &EndpointParts<'_>, valid: bool) -> bool {
    valid == (clean_endpoint(parts) && match parts.host {
        Some(host) => parts.scheme@ == "https"@
            || (parts.scheme@ == "http"@ && (host@ == "localhost"@ || host@ == "127.0.0.1"@)),
        None => false,
    })
}
}
