//! Request-scoped deferred opening account standing check overlapped with
//! initial resource authorization while preserving standing-first precedence.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
};

use futures_util::future::BoxFuture;

use crate::{
    account_deletion::{AccountDeletionError, AccountStanding, OpeningAccountStanding},
    SubjectId,
};

use super::{
    execution, AccessPurpose, AuthorizedResource, CallerContext, CredentialSource,
    ResourceAccessError, ResourceAccessService, ResourceAccessStoreError, ResourceCapability,
    ResourceTarget,
};

type DeferredStandingOutcome = Result<Option<OpeningAccountStanding>, AccountDeletionError>;

pub(super) struct DeferredOpeningStanding {
    source: Arc<dyn AccountStanding>,
    subject: SubjectId,
    published: Arc<OnceLock<OpeningAccountStanding>>,
    consumed: AtomicBool,
    result: tokio::sync::OnceCell<DeferredStandingOutcome>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<DeferredStandingOutcome>>>,
}

impl Drop for DeferredOpeningStanding {
    fn drop(&mut self) {
        if let Some(handle) = self.task.get_mut().take() {
            handle.abort();
        }
    }
}

impl DeferredOpeningStanding {
    fn new(
        source: Arc<dyn AccountStanding>,
        subject: SubjectId,
        published: Arc<OnceLock<OpeningAccountStanding>>,
        task: Option<tokio::task::JoinHandle<DeferredStandingOutcome>>,
    ) -> Self {
        Self {
            source,
            subject,
            published,
            consumed: AtomicBool::new(false),
            result: tokio::sync::OnceCell::new(),
            task: tokio::sync::Mutex::new(task),
        }
    }

    pub(super) fn covers(&self, source: &Arc<dyn AccountStanding>, subject: &SubjectId) -> bool {
        &self.subject == subject && Arc::ptr_eq(&self.source, source)
    }

    async fn resolve(&self) -> DeferredStandingOutcome {
        let outcome = self
            .result
            .get_or_init(|| async {
                let mut guard = self.task.lock().await;
                let Some(handle) = guard.as_mut() else {
                    return OpeningAccountStanding::check(&self.source, &self.subject).await;
                };
                let output = handle.await;
                *guard = None;
                match output {
                    Ok(result) => result,
                    Err(_) => Err(AccountDeletionError::Unavailable),
                }
            })
            .await
            .clone();
        if let Ok(Some(opening)) = &outcome {
            let _ = self.published.set(opening.clone());
        }
        outcome
    }

    fn claim_once(&self) -> bool {
        !self.consumed.swap(true, Ordering::SeqCst)
    }
}

tokio::task_local! {
    static DEFERRED_OPENING_STANDING: Arc<DeferredOpeningStanding>;
}

pub(super) fn claim_deferred_standing(subject: &SubjectId) -> Option<Arc<DeferredOpeningStanding>> {
    DEFERRED_OPENING_STANDING
        .try_with(|deferred| {
            (&deferred.subject == subject && deferred.claim_once()).then(|| deferred.clone())
        })
        .ok()
        .flatten()
}

pub(super) async fn resolve_deferred_standing(
    deferred: Arc<DeferredOpeningStanding>,
) -> Result<(), ResourceAccessError> {
    map_deferred_standing(deferred.resolve().await)
}

fn map_deferred_standing(outcome: DeferredStandingOutcome) -> Result<(), ResourceAccessError> {
    match outcome {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(ResourceAccessError::AccountDeletionInProgress),
        Err(_) => Err(ResourceAccessStoreError::Unavailable.into()),
    }
}

impl ResourceAccessService {
    /// Share one opening check with initial authorization. Without a pre-spawned
    /// task the check starts at submission, or before returning an invalid request.
    pub async fn scope_deferred_opening_standing<T>(
        source: Arc<dyn AccountStanding>,
        subject: SubjectId,
        published: Arc<OnceLock<OpeningAccountStanding>>,
        task: Option<
            tokio::task::JoinHandle<Result<Option<OpeningAccountStanding>, AccountDeletionError>>,
        >,
        future: impl Future<Output = T>,
    ) -> (
        T,
        Result<Option<OpeningAccountStanding>, AccountDeletionError>,
    ) {
        let deferred = Arc::new(DeferredOpeningStanding::new(
            source, subject, published, task,
        ));
        let output = DEFERRED_OPENING_STANDING
            .scope(deferred.clone(), future)
            .await;
        let standing = deferred.resolve().await;
        (output, standing)
    }

    /// Await any unconsumed deferred opening standing check for `subject`
    /// before performing outer idempotency writes on invalid-body paths.
    pub async fn require_deferred_opening_standing(
        subject: &SubjectId,
    ) -> Result<(), ResourceAccessError> {
        let Some(deferred) = claim_deferred_standing(subject) else {
            return Ok(());
        };
        map_deferred_standing(deferred.resolve().await)
    }

    /// Borrow the in-flight deferred opening standing task for `subject`
    /// without consuming it so direct admission can overlap its resolution
    /// with the opening snapshot while preserving fallback reuse.
    pub fn peek_deferred_opening_standing(
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Option<BoxFuture<'static, Result<(), ResourceAccessError>>> {
        DEFERRED_OPENING_STANDING
            .try_with(|deferred| {
                deferred.covers(source, subject).then(|| {
                    let deferred = deferred.clone();
                    Box::pin(async move { map_deferred_standing(deferred.resolve().await) })
                        as BoxFuture<'static, Result<(), ResourceAccessError>>
                })
            })
            .ok()
            .flatten()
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
