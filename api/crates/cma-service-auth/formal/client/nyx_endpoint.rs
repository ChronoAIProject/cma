use cma_service_auth::{
    accepts_client_credentials, accepts_issuer_url, accepts_resource_url, check_bounded_text,
    UrlFields,
};
use vstd::prelude::*;

verus! {

pub fn check_issuer_url(scheme: &str, host: Option<&str>, fields: &UrlFields<'_>) {
    let root = UrlFields {
        username: "", password: None, query: None, fragment: None, path: "/",
    };
    let local = accepts_issuer_url("http", Some("127.0.0.1"), &root);
    let remote = accepts_issuer_url("http", Some("identity.test"), &root);
    let secure = accepts_issuer_url("https", Some("identity.test"), &root);
    let hostless = accepts_issuer_url("https", None, &root);
    proof {
        reveal_strlit("");
        reveal_strlit("/");
        reveal_strlit("http");
        reveal_strlit("https");
        reveal_strlit("127.0.0.1");
        reveal_strlit("identity.test");
        reveal_strlit("localhost");
        reveal_strlit("[::1]");
    }
    assert(local && !remote && secure && !hostless); // checks issuer_url_rule as nyx-issuer-url with nyx_endpoint::check_issuer_url in nyx_endpoint::issuer_and_client_configuration_require_exact_inputs

    let allowed = accepts_issuer_url(scheme, host, fields);
    assert(allowed ==> host.is_some() && fields.path@ == "/"@
        && fields.username@.len() == 0 && fields.password.is_none()
        && fields.query.is_none() && fields.fragment.is_none());
}

pub fn check_client_credentials(client_id: &str, secret_bytes: usize) {
    let valid_id = check_bounded_text(client_id, 256);
    let actual = accepts_client_credentials(client_id, secret_bytes);
    let first = accepts_client_credentials(client_id, 1);
    let last = accepts_client_credentials(client_id, 8192);
    let over = accepts_client_credentials(client_id, 8193);
    let empty = accepts_client_credentials(client_id, 0);
    assert(actual == (valid_id && 1 <= secret_bytes <= 8192) && first == valid_id && last == valid_id && !over && !empty); // checks client_credentials_rule as nyx-client-credentials with nyx_endpoint::check_client_credentials in nyx_endpoint::issuer_and_client_configuration_require_exact_inputs
}

pub fn check_resource_url(resource: &str, issuer: &str, path: &str, fields: &UrlFields<'_>) {
    let parts = UrlFields {
        username: "", password: None, query: None, fragment: None, path: "/proxy/service",
    };
    let matching = accepts_resource_url("https://id.test:8443", "https://id.test:8443", "/proxy/service", &parts);
    let port_mismatch = accepts_resource_url("https://id.test:8443", "https://id.test", "/proxy/service", &parts);
    let path_mismatch = accepts_resource_url("https://id.test:8443", "https://id.test:8443", "/proxy/other", &parts);
    proof {
        reveal_strlit("");
        reveal_strlit("https://id.test:8443");
        reveal_strlit("https://id.test");
        reveal_strlit("/proxy/service");
        reveal_strlit("/proxy/other");
    }
    assert(matching && !port_mismatch && !path_mismatch); // checks resource_url_rule as nyx-resource-url with nyx_endpoint::check_resource_url in nyx_endpoint::issuer_and_client_configuration_require_exact_inputs

    let allowed = accepts_resource_url(resource, issuer, path, fields);
    assert(allowed ==> resource@ == issuer@ && fields.path@ == path@
        && fields.username@.len() == 0 && fields.password.is_none()
        && fields.query.is_none() && fields.fragment.is_none());
}

}
