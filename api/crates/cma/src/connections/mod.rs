//! Connection store composition.

use std::sync::Arc;

use axum::{extract::FromRequestParts, http::request::Parts, Router};
use cma_connections::{BrowserConnections, ConsentCaller, StoredConnectionTargets};
use layer1_public::{AuthenticatedCaller, AuthenticatedResourceCaller};
use layer2_core::{account_deletion::OwnerSessionAuthority, Caller};

use crate::{auth::AuthState, store::MongoStores};

mod access_request_targets;
mod credential_prerequisite;
pub(crate) use credential_prerequisite::{connection_identity, credential_prerequisite};
mod launch_targets;
mod profile_services;
mod profile_targets;
mod provenance_targets;
mod runtime_subscription;
pub(crate) use runtime_subscription::runtime_subscriptions;
mod target_baseline;
mod target_resources;

pub(crate) struct BrowserCaller(pub(crate) Caller);

impl<S: Send + Sync> FromRequestParts<S> for BrowserCaller {
    type Rejection = <AuthenticatedCaller as FromRequestParts<S>>::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedCaller(caller) =
            AuthenticatedCaller::from_request_parts(parts, state).await?;
        Ok(Self(caller))
    }
}

impl From<BrowserCaller> for Caller {
    fn from(value: BrowserCaller) -> Self {
        value.0
    }
}

struct BrowserConsentCaller(ConsentCaller);

impl<S: Send + Sync> FromRequestParts<S> for BrowserConsentCaller {
    type Rejection = <AuthenticatedResourceCaller as FromRequestParts<S>>::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedResourceCaller {
            context,
            credential,
        } = AuthenticatedResourceCaller::from_request_parts(parts, state).await?;
        let session_owner = parts
            .extensions
            .get::<OwnerSessionAuthority>()
            .map(|authority| authority.subject().clone());
        Ok(Self(ConsentCaller {
            caller: context.caller,
            credential_source: context.credential_source,
            session_owner,
            credential: credential
                .map(|credential| cma_auth::SecretValue::new(credential.into_value())),
        }))
    }
}

impl From<BrowserConsentCaller> for ConsentCaller {
    fn from(value: BrowserConsentCaller) -> Self {
        value.0
    }
}

pub(crate) fn router(state: Arc<BrowserConnections>, auth: Arc<AuthState>) -> Router {
    cma_connections::router::<BrowserCaller, BrowserConsentCaller>(state, auth)
}

pub(crate) fn stored_targets(
    stores: &MongoStores,
    policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
) -> Arc<StoredConnectionTargets> {
    Arc::new(StoredConnectionTargets {
        provenance: stores.sandbox_model.clone(),
        access_requests: stores.sandbox_model.clone(),
        resources: stores.sandbox_model.clone(),
        sandbox_profiles: stores.sandbox_profiles.clone(),
        launches: Arc::new(launch_targets::LaunchTargets {
            triggers: stores.trigger_definitions.clone(),
            profiles: stores.sandbox_profiles.clone(),
        }),
        baseline: Arc::new(target_baseline::SandboxBaselines(policy)),
    })
}

#[cfg(test)]
mod browser_repository_access_tests;
#[cfg(test)]
mod subscription_caller_tests;
#[cfg(test)]
mod targets_scope_tests;
