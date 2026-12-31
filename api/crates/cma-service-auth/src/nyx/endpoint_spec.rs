use crate::bounded_text::bounded_text_rule;

verus! {

pub open spec fn issuer_url_rule(scheme: &str, host: Option<&str>, fields: &UrlFields<'_>, result: bool) -> bool {
    let authority = match host {
        None => false,
        Some(name) => scheme@ == "https"@ || (scheme@ == "http"@
            && (name@ == "localhost"@ || name@ == "127.0.0.1"@ || name@ == "[::1]"@)),
    };
    result == (authority && fields.username@.len() == 0 && fields.password.is_none()
        && fields.query.is_none() && fields.fragment.is_none() && fields.path@ == "/"@)
}

pub open spec fn client_credentials_rule(client_id: &str, secret_bytes: usize, result: bool) -> bool {
    result == (bounded_text_rule(client_id@, 256, true) && 1 <= secret_bytes <= 8192)
}

pub open spec fn resource_url_rule(resource_origin: &str, issuer_origin: &str, expected_path: &str, fields: &UrlFields<'_>, result: bool) -> bool {
    result == (issuer_origin@ == resource_origin@ && expected_path@ == fields.path@
        && fields.username@.len() == 0 && fields.password.is_none()
        && fields.query.is_none() && fields.fragment.is_none())
}

}
