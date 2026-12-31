//! Extract authenticated identity and delegated credentials at public boundaries.

use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
};
use layer2_core::{Authorization, Caller, SubjectId};
use zeroize::Zeroize;

use crate::{
    identity_custody::{middleware_authorization, optional_caller, required_observation},
    rest::{problem_document, problem_response},
};

/// Additional authentication scope established by trusted middleware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthMethod {
    BindingKey { binding_id: String },
}

/// The authenticated principal for the current request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedSubject(pub SubjectId);

impl AuthenticatedSubject {
    pub fn subject(&self) -> &SubjectId {
        &self.0
    }
}

/// The authenticated caller and authority resolved by middleware.
#[derive(Debug, Clone)]
pub struct AuthenticatedCaller(pub Caller);

impl<S> FromRequestParts<S> for AuthenticatedCaller
where
    S: Send + Sync,
{
    type Rejection = NotAuthenticated;

    // formal: core — Bind the observed subject and exact middleware grants. | Axum Extensions | identity_custody::required_observation, identity_custody::middleware_authorization, cma_types::Caller::new
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let subject = required_observation(
            parts.extensions.get::<AuthenticatedSubject>().cloned(),
            NotAuthenticated,
        )?;
        let authorization =
            middleware_authorization(parts.extensions.get::<Authorization>().cloned());
        Ok(Self(Caller::new(subject.0, authorization)))
    }
}

impl<S> OptionalFromRequestParts<S> for AuthenticatedCaller
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    // formal: core — Optional legacy extraction exposes exactly a successful caller. | Axum extractor trait | identity_custody::optional_caller
    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(optional_caller(
            <Self as FromRequestParts<S>>::from_request_parts(parts, state).await,
        ))
    }
}

impl<S> FromRequestParts<S> for AuthenticatedSubject
where
    S: Send + Sync,
{
    type Rejection = NotAuthenticated;

    // formal: core — Require the trusted middleware subject and forward its exact value. | Axum Extensions | identity_custody::required_observation
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        required_observation(
            parts.extensions.get::<AuthenticatedSubject>().cloned(),
            NotAuthenticated,
        )
    }
}

/// A credential delegated for exactly one outbound request.
#[derive(Clone)]
pub struct DelegatedCredential(String);

impl DelegatedCredential {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &str {
        &self.0
    }

    pub fn into_value(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl std::fmt::Debug for DelegatedCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DelegatedCredential(<redacted {} bytes>)", self.0.len())
    }
}

impl Drop for DelegatedCredential {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Rejection returned when no verified subject is present.
#[derive(Debug)]
pub struct NotAuthenticated;

impl IntoResponse for NotAuthenticated {
    fn into_response(self) -> Response {
        let status = StatusCode::UNAUTHORIZED;
        problem_response(
            status,
            problem_document(
                status,
                "not-authenticated",
                "This operation requires an authenticated subject.",
                "not_authenticated",
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn middleware_identity_is_extracted_with_default_deny_authority() {
        let mut request = axum::http::Request::builder().body(()).unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new("subject-a")));
        let (mut parts, _) = request.into_parts();

        let caller =
            <AuthenticatedCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
                .await
                .unwrap();
        assert_eq!(caller.0.subject.as_str(), "subject-a");
        assert_eq!(caller.0.authorization, Authorization::none());
    }

    #[test]
    fn delegated_credentials_are_redacted() {
        let credential = DelegatedCredential::new("bearer-secret".into());
        assert!(!format!("{credential:?}").contains("bearer-secret"));
        assert_eq!(credential.value(), "bearer-secret");
    }
}
