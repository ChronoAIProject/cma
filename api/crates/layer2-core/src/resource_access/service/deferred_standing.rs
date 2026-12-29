use std::{
    future::Future,
    sync::{Arc, OnceLock},
};

use cma_access::deferred_standing::{
    self, DeferredAuthorization, DeferredOpeningStanding, DeferredStandingOutcome,
    DeferredStandingRefusal,
};
use futures_util::future::BoxFuture;

use crate::{
    account_deletion::{AccountStanding, OpeningAccountStanding},
    SubjectId,
};

use super::{
    execution, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStoreError, ResourceCapability,
    ResourceTarget,
};

pub(super) use cma_access::deferred_standing::claim_deferred_standing;

pub(super) async fn resolve_deferred_standing(
    deferred: Arc<DeferredOpeningStanding>,
) -> Result<(), ResourceAccessError> {
    deferred_standing::require_available(deferred.resolve().await).map_err(Into::into)
}

impl From<DeferredStandingRefusal> for ResourceAccessError {
    fn from(refusal: DeferredStandingRefusal) -> Self {
        match refusal {
            DeferredStandingRefusal::Erasing => Self::AccountDeletionInProgress,
            DeferredStandingRefusal::Unavailable => ResourceAccessStoreError::Unavailable.into(),
        }
    }
}

impl ResourceAccessService {
    /// Share one opening check with initial authorization.
    pub async fn scope_deferred_opening_standing<T>(
        source: Arc<dyn AccountStanding>,
        subject: SubjectId,
        published: Arc<OnceLock<OpeningAccountStanding>>,
        task: Option<tokio::task::JoinHandle<DeferredStandingOutcome>>,
        future: impl Future<Output = T>,
    ) -> (T, DeferredStandingOutcome) {
        deferred_standing::scope_deferred_opening_standing(source, subject, published, task, future)
            .await
    }

    /// Await unconsumed standing before any outer idempotency write.
    pub async fn require_deferred_opening_standing(
        subject: &SubjectId,
    ) -> Result<(), ResourceAccessError> {
        deferred_standing::require_deferred_opening_standing(subject)
            .await
            .map_err(Into::into)
    }

    /// Borrow the matching in-flight check without consuming it.
    pub fn peek_deferred_opening_standing(
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Option<BoxFuture<'static, Result<(), ResourceAccessError>>> {
        deferred_standing::peek_deferred_opening_standing(source, subject).map(|standing| {
            Box::pin(async move { standing.await.map_err(Into::into) }) as BoxFuture<'static, _>
        })
    }

    pub(super) fn authorize_after_deferred_standing<'a>(
        &'a self,
        context: &'a CallerContext,
        credential: Option<&'a str>,
        target: &'a ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        deferred: Arc<DeferredOpeningStanding>,
    ) -> BoxFuture<'a, Result<AuthorizedResource, ResourceAccessError>> {
        Box::pin(deferred_standing::authorize_after_deferred_standing(
            self, context, credential, target, capability, purpose, deferred,
        ))
    }
}

#[async_trait::async_trait]
impl DeferredAuthorization for ResourceAccessService {
    type Snapshot = ResourceAccessSnapshot;
    type Authorized = AuthorizedResource;
    type Error = ResourceAccessError;

    fn standing_source(&self) -> &Arc<dyn AccountStanding> {
        &self.standing
    }

    async fn require_caller_standing(&self, subject: &SubjectId) -> Result<(), Self::Error> {
        self.require_account_available(subject, false).await
    }

    async fn require_execution_active(&self) -> Result<(), Self::Error> {
        if let Some(policy) = &self.execution {
            policy
                .require_active()
                .await
                .map_err(execution::access_error)?;
        }
        Ok(())
    }

    async fn authorize_current_binding(
        &self,
        context: &CallerContext,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authorized, Self::Error> {
        self.authorize_binding(context, target, capability).await
    }

    async fn opening_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<Self::Snapshot, Self::Error> {
        self.opening_snapshot(target, None).await
    }

    async fn authorize_current_snapshot(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        snapshot: Self::Snapshot,
    ) -> Result<Self::Authorized, Self::Error> {
        self.authorize_with_snapshot(context, credential, target, capability, purpose, snapshot)
            .await
    }
}
