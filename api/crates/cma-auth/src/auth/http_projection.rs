//! Public HTTP projection supplied by the application that mounts auth.

use async_trait::async_trait;
use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{request::Parts, Extensions, StatusCode},
    response::Response,
};
use layer2_core::{
    account_deletion::AccountDeletionError, resource_access::CallerContext, Caller, SubjectId,
};
use std::sync::Arc;

use super::AuthState;
use crate::SecretValue;

pub struct RouteContract {
    pub control_receipt: &'static str,
    pub creation_lookup: &'static str,
    pub worker_classifier: &'static str,
    pub runtime_projection: &'static str,
    pub runtime_read_permission: &'static str,
    pub create_paths: &'static [&'static str],
    pub create_refusal_header: &'static str,
    pub create_refusal_value: &'static str,
}

pub enum IdentityMarker {
    Subject(SubjectId),
    BindingKey(String),
    Delegated(String),
    GuildSharePerson(SubjectId),
    CreationLookup(SubjectId),
    RuntimeSwitchReader,
    GatewayService(SubjectId),
}

pub enum Refusal<'a> {
    ControlReceiptAuthenticationRequired,
    ControlReceiptUnavailable,
    CreationLookup(StatusCode),
    Worker(StatusCode, &'a str, &'a str),
    AccountDeletion(AccountDeletionError),
    SandboxBackendUnavailable,
}

/// Carries the public route, extractor, extension, and response contracts.
/// Authorization and the order of refusals are owned by the auth caller.
#[async_trait]
pub trait HttpProjection: Send + Sync {
    fn routes(&self) -> &'static RouteContract;
    fn is_runtime_switch_route(&self, path: &str) -> bool;
    fn is_guild_share_route(&self, path: &str) -> bool;
    fn is_covered_creation_key(&self, key: &str) -> bool;
    fn make_runtime_switch_response_private(&self, response: &mut Response);
    fn attach(&self, extensions: &mut Extensions, marker: IdentityMarker);
    fn clear_ambient_credential(&self, extensions: &mut Extensions);
    fn refusal(&self, refusal: Refusal<'_>) -> Response;
    async fn caller(&self, parts: &mut Parts) -> Option<Caller>;
    async fn resource_caller(&self, parts: &mut Parts) -> Result<ResourceCaller, Response>;
    async fn optional_resource_caller(
        &self,
        parts: &mut Parts,
    ) -> Result<Option<ResourceCaller>, Response>;
}

pub struct ResourceCaller {
    pub context: CallerContext,
    pub credential: Option<SecretValue>,
}

pub(super) struct SessionCaller(pub Caller);

impl OptionalFromRequestParts<Arc<AuthState>> for SessionCaller {
    type Rejection = std::convert::Infallible;

    // formal: no decision — Await the HTTP projection, wrap a present caller and preserve absence.
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AuthState>,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(state.http_projection.caller(parts).await.map(Self))
    }
}

impl FromRequestParts<Arc<AuthState>> for ResourceCaller {
    type Rejection = Response;

    // formal: no decision — Forward the HTTP projection's required caller or refusal unchanged.
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AuthState>,
    ) -> Result<Self, Self::Rejection> {
        state.http_projection.resource_caller(parts).await
    }
}

impl OptionalFromRequestParts<Arc<AuthState>> for ResourceCaller {
    type Rejection = Response;

    // formal: no decision — Forward the HTTP projection's optional caller and refusal unchanged.
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AuthState>,
    ) -> Result<Option<Self>, Self::Rejection> {
        state.http_projection.optional_resource_caller(parts).await
    }
}
