use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::request::Parts,
};
use layer2_core::resource_access::CallerContext;

use crate::{
    identity_custody::{optional_resource, same_request_caller, ResourceExtraction},
    AuthenticatedCaller, DelegatedCredential,
};

/// Nonsecret verified identity plus the optional request credential, with the
/// same redaction and zeroization as existing outbound credential handling.
#[derive(Debug, Clone)]
pub struct AuthenticatedResourceCaller {
    pub context: CallerContext,
    pub credential: Option<DelegatedCredential>,
}

impl AuthenticatedResourceCaller {
    /// Borrow the verified caller and credential for a command approval.
    pub fn approval_context(&self) -> (&CallerContext, Option<&str>) {
        (
            &self.context,
            self.credential.as_ref().map(DelegatedCredential::value),
        )
    }
}

impl<S: Send + Sync> FromRequestParts<S> for AuthenticatedResourceCaller {
    type Rejection = crate::auth::NotAuthenticated;

    // formal: core — Require principal validation, then compare both actual caller identities and all grants before releasing the context and credential. | Axum Extensions and CallerContext::validate_principal | identity_custody::same_request_caller
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedCaller(caller) =
            <AuthenticatedCaller as FromRequestParts<S>>::from_request_parts(parts, state).await?;
        let context = parts
            .extensions
            .get::<CallerContext>()
            .cloned()
            .filter(|context| {
                context.validate_principal()
                    && same_request_caller(
                        caller.subject.as_str(),
                        caller.authorization.iter(),
                        context.caller.subject.as_str(),
                        context.caller.authorization.iter(),
                    )
            })
            .ok_or(crate::auth::NotAuthenticated)?;
        Ok(Self {
            context,
            credential: parts.extensions.get::<DelegatedCredential>().cloned(),
        })
    }
}

// Absence supports older service compositions. Invalid present context is an
// authentication error and must never silently fall back to legacy authority.
impl<S: Send + Sync> OptionalFromRequestParts<S> for AuthenticatedResourceCaller {
    type Rejection = crate::auth::NotAuthenticated;

    // formal: core — Only absence enables fallback. Pass the present extractor's full outcome. | Axum Extensions and async extractor | identity_custody::optional_resource
    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        match optional_resource(parts.extensions.get::<CallerContext>().is_some()) {
            ResourceExtraction::Absent => Ok(None),
            ResourceExtraction::Required => {
                <Self as FromRequestParts<S>>::from_request_parts(parts, state)
                    .await
                    .map(Some)
            }
        }
    }
}
