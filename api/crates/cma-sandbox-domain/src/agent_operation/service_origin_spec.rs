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

}
