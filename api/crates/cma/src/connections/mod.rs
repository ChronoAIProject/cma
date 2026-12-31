//! Connection store composition.

use std::sync::Arc;

use axum::{extract::FromRequestParts, http::request::Parts, Router};
use cma_connections::{
    BrowserConnections, ConnectionSandboxStore, ConsentCaller, StoredConnectionTargets,
};
use layer1_public::{AuthenticatedCaller, AuthenticatedResourceCaller};
use layer2_core::{
    account_deletion::OwnerSessionAuthority, sandbox::agent_access::AgentAccessError, Caller,
    ServiceId, SubjectId,
};

use crate::{
    auth::AuthState,
    store::{MongoSandboxStore, MongoStores},
};

mod credential_prerequisite;
mod launch_targets;
mod profile_targets;
mod runtime_subscription;
mod target_baseline;
mod target_resources;
pub(crate) use credential_prerequisite::credential_prerequisite;
pub(crate) use runtime_subscription::runtime_subscriptions;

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
            credential,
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

#[async_trait::async_trait]
impl ConnectionSandboxStore for MongoSandboxStore {
    async fn access_request_connection_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AgentAccessError> {
        self.access_request_connection_services(owner, id).await
    }
}

// formal: no decision — Wire the existing stores and policy source into the target ports.
pub(crate) fn stored_targets(
    stores: &MongoStores,
    policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
) -> Arc<StoredConnectionTargets> {
    Arc::new(StoredConnectionTargets {
        sandbox_model: stores.sandbox_model.clone(),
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
mod targets_scope_tests;
