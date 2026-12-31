use vstd::utf8::encode_utf8;

verus! {

pub open spec fn operation_service_origin_rule(
    original: &str, parts: ServiceOriginParts, valid: bool,
) -> bool {
    let text = original@;
    valid == (parts.scheme@ == "https"@
        && parts.host is Some
        && parts.username@.len() == 0
        && parts.password is None
        && parts.path@ == "/"@
        && parts.query is None
        && parts.fragment is None
        && encode_utf8(text).len() <= 2048
        && (text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace())))
}

pub open spec fn refresh_origin_parse_input_rule(
    revision: u64, original: Option<&str>, result: Result<Option<&str>, crate::SandboxModelError>,
) -> bool {
    result == if revision == 0 {
        Err::<Option<&str>, crate::SandboxModelError>(crate::SandboxModelError::InvalidValue {
            field: "agent.operation.intent"
        })
    } else {
        Ok::<Option<&str>, crate::SandboxModelError>(original)
    }
}

pub open spec fn observed_service_origin_rule(
    observed: Option<ObservedServiceOrigin<'_>>, allowed: bool,
) -> bool {
    match observed {
        None => allowed,
        Some(row) => match row.parts {
            None => !allowed,
            Some(parts) => operation_service_origin_rule(row.original, parts, allowed),
        },
    }
}


}
