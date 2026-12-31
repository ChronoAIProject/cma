use crate::bounded_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("endpoint_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UrlFields<'a> {
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub path: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuer_url_rule(scheme, host, fields, result)))]
pub fn accepts_issuer_url(scheme: &str, host: Option<&str>, fields: &UrlFields<'_>) -> bool {
    let loopback = matches!(host, Some(name) if name == "localhost" || name == "127.0.0.1" || name == "[::1]");
    (scheme == "https" || scheme == "http" && loopback)
        && host.is_some()
        && fields.username.is_empty()
        && fields.password.is_none()
        && fields.query.is_none()
        && fields.fragment.is_none()
        && fields.path == "/"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures client_credentials_rule(client_id, secret_bytes, result)))]
pub fn accepts_client_credentials(client_id: &str, secret_bytes: usize) -> bool {
    bounded_text(client_id, 256) && secret_bytes != 0 && secret_bytes <= 8192
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_url_rule(resource_origin, issuer_origin, expected_path, fields, result)))]
pub fn accepts_resource_url(
    resource_origin: &str,
    issuer_origin: &str,
    expected_path: &str,
    fields: &UrlFields<'_>,
) -> bool {
    resource_origin == issuer_origin
        && fields.query.is_none()
        && fields.fragment.is_none()
        && fields.username.is_empty()
        && fields.password.is_none()
        && fields.path == expected_path
}
