//! These tests inject a resolved caller at the Connections router.

use axum::{
    http::{request::Parts, Extensions},
    response::Response,
};
use cma_auth::auth::http_projection::{
    HttpProjection, IdentityMarker, Refusal, ResourceCaller, RouteContract,
};
use layer2_core::Caller;

pub(crate) static PROJECTION: &dyn HttpProjection = &FixtureProjection;

struct FixtureProjection;

fn unexpected_projection() -> ! {
    panic!("connections fixtures supply the caller directly")
}

#[async_trait::async_trait]
impl HttpProjection for FixtureProjection {
    fn routes(&self) -> &'static RouteContract {
        unexpected_projection()
    }

    fn is_runtime_switch_route(&self, _: &str) -> bool {
        unexpected_projection()
    }

    fn is_guild_share_route(&self, _: &str) -> bool {
        unexpected_projection()
    }

    fn is_covered_creation_key(&self, _: &str) -> bool {
        unexpected_projection()
    }

    fn make_runtime_switch_response_private(&self, _: &mut Response) {
        unexpected_projection()
    }

    fn attach(&self, _: &mut Extensions, _: IdentityMarker) {
        unexpected_projection()
    }

    fn clear_ambient_credential(&self, _: &mut Extensions) {
        unexpected_projection()
    }

    fn refusal(&self, _: Refusal<'_>) -> Response {
        unexpected_projection()
    }

    async fn caller(&self, _: &mut Parts) -> Option<Caller> {
        unexpected_projection()
    }

    async fn resource_caller(&self, _: &mut Parts) -> Result<ResourceCaller, Response> {
        unexpected_projection()
    }

    async fn optional_resource_caller(
        &self,
        _: &mut Parts,
    ) -> Result<Option<ResourceCaller>, Response> {
        unexpected_projection()
    }
}
