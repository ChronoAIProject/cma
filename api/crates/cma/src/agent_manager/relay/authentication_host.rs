use super::*;
use axum::http::{HeaderMap, Method};

#[cfg(test)]
use axum::http::Uri;
#[cfg(test)]
use cma_conversation_service::relay_authentication::REQUEST_ID;
pub(super) use cma_conversation_service::relay_authentication::{forwarded, Proof, WriteNotEntered};
#[cfg(test)]
use ring::hmac;

pub(crate) struct RelayHost;
pub(super) type Authentication =
    cma_conversation_service::relay_authentication::Authentication<RelayHost>;

impl cma_conversation_service::relay_authentication::RelayAuthenticationHost for RelayHost {
    fn request_id(headers: &HeaderMap) -> Option<&str> {
        layer1_public::rest::request_id_from_headers(headers)
    }

    fn settings_patch(path: &str, method: &Method) -> bool {
        http::settings_patch(path, method)
    }
}

#[cfg(test)]
impl cma_conversation_service::relay_authentication::RelayAuthenticationFixtures for RelayHost {}

#[cfg(test)]
#[path = "authentication_tests.rs"]
mod tests;
