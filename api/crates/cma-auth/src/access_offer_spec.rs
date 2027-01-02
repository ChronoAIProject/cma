verus! {

pub open spec fn refusal_answer_rule(
    status: u16, code: &str, fields: IssuanceFields, link: bool, result: Option<FetchAnswer>,
) -> bool {
    let named = if fields.binding_id || fields.access_token { None } else { Some(code) };
    let application = named.is_some() && status == 403 && code@ =~= "exchange_not_allowed"@;
    let consent = named.is_some() && status == 409 && code@ =~= "consent_required"@;
    let metadata = fields.refresh_token || fields.token_type || fields.issued_token_type || fields.expires_in;
    if application && metadata {
        result == Some(FetchAnswer::Unclear)
    } else if consent && !link {
        result.is_none()
    } else {
        result.is_some() && crate::person_access::fetch_answer_rule(status, named, false, None, result.unwrap())
    }
}

}
