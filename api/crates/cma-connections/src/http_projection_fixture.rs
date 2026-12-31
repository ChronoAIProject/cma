//! Authentication projection for the connection-route tests.

use async_trait::async_trait;
use axum::{
    extract::OptionalFromRequestParts,
    http::{request::Parts, Extensions},
    response::Response,
};
use cma_auth::auth::http_projection::{
    HttpProjection, IdentityMarker, Refusal, ResourceCaller, RouteContract,
};
use layer1_public::{
    responses::v2,
    rest::{admin::runtime_switches, create_refusal, creation_outcomes, worker_credentials},
    AuthMethod, AuthenticatedCaller, AuthenticatedSubject, DelegatedCredential,
};
use layer2_core::Caller;

pub(crate) static PROJECTION: &dyn HttpProjection = &ConnectionProjection;

const ROUTES: RouteContract = RouteContract {
    control_receipt: v2::CONTROL_RECEIPT_PATH,
    creation_lookup: creation_outcomes::LOOKUP_PATH,
    worker_classifier: worker_credentials::WORKER_CLASSIFIER_PATH,
    runtime_projection: runtime_switches::PROJECTION_PATH,
    runtime_read_permission: runtime_switches::READ_PERMISSION,
    create_paths: &create_refusal::CREATE_PATHS,
    create_refusal_header: create_refusal::HEADER,
    create_refusal_value: create_refusal::NOT_ADMITTED,
};

struct ConnectionProjection;

#[async_trait]
impl HttpProjection for ConnectionProjection {
    fn routes(&self) -> &'static RouteContract {
        &ROUTES
    }

    fn is_runtime_switch_route(&self, path: &str) -> bool {
        runtime_switches::matches_path(path)
    }

    fn is_guild_share_route(&self, path: &str) -> bool {
        layer1_public::rest::guild_shares_matches_path(path)
    }

    fn is_covered_creation_key(&self, key: &str) -> bool {
        creation_outcomes::is_covered_key(key)
    }

    fn make_runtime_switch_response_private(&self, response: &mut Response) {
        runtime_switches::private_response(response);
    }

    fn attach(&self, extensions: &mut Extensions, marker: IdentityMarker) {
        match marker {
            IdentityMarker::Subject(subject) => {
                extensions.insert(AuthenticatedSubject(subject));
            }
            IdentityMarker::BindingKey(binding_id) => {
                extensions.insert(AuthMethod::BindingKey { binding_id });
            }
            IdentityMarker::Delegated(credential) => {
                extensions.insert(DelegatedCredential::new(credential));
            }
            _ => panic!("unexpected identity marker on a connection route"),
        }
    }

    fn clear_ambient_credential(&self, extensions: &mut Extensions) {
        extensions.remove::<DelegatedCredential>();
        extensions.remove::<AuthMethod>();
    }

    fn refusal(&self, _: Refusal<'_>) -> Response {
        panic!("connection tests must use the connection routes' own refusals")
    }

    async fn caller(&self, parts: &mut Parts) -> Option<Caller> {
        <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(parts, &())
            .await
            .unwrap_or_else(|never| match never {})
            .map(|AuthenticatedCaller(caller)| caller)
    }

    async fn resource_caller(&self, _: &mut Parts) -> Result<ResourceCaller, Response> {
        panic!("test routes supply their own verified resource caller")
    }

    async fn optional_resource_caller(
        &self,
        _: &mut Parts,
    ) -> Result<Option<ResourceCaller>, Response> {
        panic!("test routes supply their own verified resource caller")
    }
}
