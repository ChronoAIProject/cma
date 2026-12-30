use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::request::Parts,
};
use layer2_core::resource_access::{CallerContext, CredentialSource};

use crate::{
    owner_redemption_allowed, AuthenticatedCaller, Caller, DelegatedCredential,
    ResourceCredentialClass,
};

// formal: no decision — Carry the exact native custody variant into the pure rules without its clock or grant data.
pub(crate) fn resource_credential_class(source: CredentialSource) -> ResourceCredentialClass {
    match source {
        CredentialSource::Retained => ResourceCredentialClass::Retained,
        CredentialSource::Delegated { .. } => ResourceCredentialClass::Delegated,
        CredentialSource::Binding => ResourceCredentialClass::Binding,
        CredentialSource::Independent { .. } => ResourceCredentialClass::Independent,
        CredentialSource::IdentityProxy { .. } => ResourceCredentialClass::IdentityProxy,
        CredentialSource::RequestBoundRead { .. } => ResourceCredentialClass::RequestBoundRead,
    }
}

// formal: core — Use the Layer 2 principal check, which reads SystemTime for request-bound credentials, and pass the native actor to the pure admission rule. | request_rules::owner_redemption_allowed
pub(crate) fn allows_owner_redemption(context: &CallerContext, caller: &Caller) -> bool {
    let caller_matches = &context.caller == caller;
    owner_redemption_allowed(
        caller_matches,
        caller_matches && context.validate_principal(),
        resource_credential_class(context.credential_source),
        &context.actor,
    )
}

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

    // formal: core — Read Axum extensions and validate the Layer 2 principal before releasing the context. | request_rules::verify_resource_context
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedCaller(caller) =
            <AuthenticatedCaller as FromRequestParts<S>>::from_request_parts(parts, state).await?;
        let context = parts
            .extensions
            .get::<CallerContext>()
            .cloned()
            .ok_or(crate::auth::NotAuthenticated)?;
        let principal_valid = context.validate_principal();
        let caller_matches = context.caller == caller;
        let context = crate::verify_resource_context(context, principal_valid, caller_matches)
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

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        if parts.extensions.get::<CallerContext>().is_none() {
            return Ok(None);
        }
        <Self as FromRequestParts<S>>::from_request_parts(parts, state)
            .await
            .map(Some)
    }
}
