use std::{
    future::Future,
    sync::{Arc, OnceLock},
};

use cma_access::deferred_standing::{
    self, DeferredOpeningStanding, DeferredStandingOutcome, DeferredStandingRefusal,
};
use futures_util::future::BoxFuture;

use crate::{
    account_deletion::{AccountStanding, OpeningAccountStanding},
    SubjectId,
};

use super::{
    execution, AccessPurpose, AuthorizedResource, CallerContext, CredentialSource,
    ResourceAccessError, ResourceAccessService, ResourceAccessStoreError, ResourceCapability,
    ResourceTarget,
};

pub(super) use cma_access::deferred_standing::claim_deferred_standing;

pub(super) async fn resolve_deferred_standing(
    deferred: Arc<DeferredOpeningStanding>,
) -> Result<(), ResourceAccessError> {
    map_deferred_standing(deferred.resolve().await)
}

fn map_deferred_standing(outcome: DeferredStandingOutcome) -> Result<(), ResourceAccessError> {
    deferred_standing::require_available(outcome).map_err(standing_refusal)
}

fn standing_refusal(refusal: DeferredStandingRefusal) -> ResourceAccessError {
    match refusal {
        DeferredStandingRefusal::Erasing => ResourceAccessError::AccountDeletionInProgress,
        DeferredStandingRefusal::Unavailable => ResourceAccessStoreError::Unavailable.into(),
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
            .map_err(standing_refusal)
    }

    /// Borrow the matching in-flight check without consuming it.
    pub fn peek_deferred_opening_standing(
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Option<BoxFuture<'static, Result<(), ResourceAccessError>>> {
        deferred_standing::peek_deferred_opening_standing(source, subject).map(|standing| {
            Box::pin(async move { standing.await.map_err(standing_refusal) })
                as BoxFuture<'static, _>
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
        Box::pin(async move {
            let covered = deferred.covers(&self.standing, &context.caller.subject);
            if context.credential_source == CredentialSource::Binding {
                map_deferred_standing(deferred.resolve().await)?;
                if !covered {
                    self.require_account_available(&context.caller.subject, false)
                        .await?;
                }
                if let Some(policy) = &self.execution {
                    policy
                        .require_active()
                        .await
                        .map_err(execution::access_error)?;
                }
                return self.authorize_binding(context, target, capability).await;
            }
            // Overlap the opening standing check with the read-only
            // opening snapshot while preserving strict standing-first error order.
            let (standing_result, local_standing, snapshot_result) = tokio::join!(
                deferred.resolve(),
                async {
                    if covered {
                        Ok(())
                    } else {
                        self.require_account_available(&context.caller.subject, false)
                            .await
                    }
                },
                async {
                    if let Some(policy) = &self.execution {
                        policy
                            .require_active()
                            .await
                            .map_err(execution::access_error)?;
                    }
                    self.opening_snapshot(target, None).await
                },
            );
            map_deferred_standing(standing_result)?;
            local_standing?;
            let snapshot = snapshot_result?;
            self.authorize_with_snapshot(context, credential, target, capability, purpose, snapshot)
                .await
        })
    }
}
