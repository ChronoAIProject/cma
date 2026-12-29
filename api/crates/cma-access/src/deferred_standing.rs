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

use cma_types::SubjectId;

use crate::account_standing::{AccountDeletionError, AccountStanding, OpeningAccountStanding};

pub type DeferredStandingOutcome = Result<Option<OpeningAccountStanding>, AccountDeletionError>;

pub struct DeferredOpeningStanding {
    source: Arc<dyn AccountStanding>,
    subject: SubjectId,
    published: Arc<OnceLock<OpeningAccountStanding>>,
    consumed: AtomicBool,
    result: tokio::sync::OnceCell<DeferredStandingOutcome>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<DeferredStandingOutcome>>>,
}

impl Drop for DeferredOpeningStanding {
    // formal: blocked — Abort the outstanding task when the scope loses its final owner. | task cancellation | tokio::sync::Mutex contains the optional JoinHandle and JoinHandle::abort cancels it. The conditional cancellation on drop is open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    fn drop(&mut self) {
        if let Some(handle) = self.task.get_mut().take() {
            handle.abort();
        }
    }
}

impl DeferredOpeningStanding {
    // formal: no decision — Retain the source, subject, publication slot and existing task in a fresh scope.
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

    // formal: core — Match both the exact standing source and the subject. | rules::opening_covers
    pub fn covers(&self, source: &Arc<dyn AccountStanding>, subject: &SubjectId) -> bool {
        crate::rules::opening_covers(Arc::ptr_eq(&self.source, source), &self.subject == subject)
    }

    // formal: blocked — Resolve at most once and publish only a successful opening. | task result | tokio::sync::OnceCell, tokio::sync::Mutex and JoinHandle::await supply the result. Join failure mapping and publication selection are open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    pub async fn resolve(&self) -> DeferredStandingOutcome {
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

    // formal: blocked — Return true only to the first claimant. | atomic claim | std::sync::atomic::AtomicBool::swap supplies and changes the claim state. The single successful claimant invariant is open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    fn claim_once(&self) -> bool {
        !self.consumed.swap(true, Ordering::SeqCst)
    }
}

tokio::task_local! {
    static DEFERRED_OPENING_STANDING: Arc<DeferredOpeningStanding>;
}

// formal: blocked — Claim a matching in-scope subject exactly once. | scoped claim | tokio::task_local and AtomicBool::swap supply the scope and claim state. Matching and claiming only the requested subject are open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
pub fn claim_deferred_standing(subject: &SubjectId) -> Option<Arc<DeferredOpeningStanding>> {
    DEFERRED_OPENING_STANDING
        .try_with(|deferred| {
            (&deferred.subject == subject && deferred.claim_once()).then(|| deferred.clone())
        })
        .ok()
        .flatten()
}

/// Share one opening check with initial authorization. Without a pre-spawned
/// task the check starts at submission, or before returning an invalid request.
// formal: blocked — Install one opening check for the supplied future and return both results. | scoped effects | tokio::task_local::LocalKey::scope and DeferredOpeningStanding::resolve execute the future and standing check. Their sequencing and result correspondence are open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
// formal: blocked — Preserve the result of a matching unconsumed opening. | standing refusal | tokio::task_local and AtomicBool::swap determine whether a claim exists. require_standing proves refusal mapping after resolution. The absent-claim result and composition are open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
pub async fn require_deferred_opening_standing(
    subject: &SubjectId,
) -> Result<(), DeferredStandingRefusal> {
    let Some(deferred) = claim_deferred_standing(subject) else {
        return Ok(());
    };
    require_available(deferred.resolve().await)
}

/// Borrow the in-flight deferred opening standing task for `subject`
/// without consuming it so direct admission can overlap its resolution
/// with the opening snapshot while preserving fallback reuse.
// formal: blocked — Borrow a matching source and subject without claiming it. | scoped observation | tokio::task_local supplies the scope. opening_covers checks the exact source and subject, and require_standing maps the result returned by the boxed async future. Peek leaves the claim untouched. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
pub fn peek_deferred_opening_standing(
    source: &Arc<dyn AccountStanding>,
    subject: &SubjectId,
) -> Option<BoxFuture<'static, Result<(), DeferredStandingRefusal>>> {
    DEFERRED_OPENING_STANDING
        .try_with(|deferred| {
            deferred.covers(source, subject).then(|| {
                let deferred = deferred.clone();
                Box::pin(async move { require_available(deferred.resolve().await) })
                    as BoxFuture<'static, Result<(), DeferredStandingRefusal>>
            })
        })
        .ok()
        .flatten()
}

pub use crate::rules::{require_standing as require_available, DeferredStandingRefusal};

use cma_types::resource_access::{
    AccessPurpose, CredentialSource, ResourceCapability, ResourceTarget,
};

use crate::CallerContext;

#[async_trait::async_trait]
pub trait DeferredAuthorization: Sync {
    type Snapshot: Send;
    type Authorized: Send;
    type Error: Send + From<DeferredStandingRefusal>;

    fn standing_source(&self) -> &Arc<dyn AccountStanding>;
    async fn require_caller_standing(&self, subject: &SubjectId) -> Result<(), Self::Error>;
    async fn require_execution_active(&self) -> Result<(), Self::Error>;
    async fn authorize_current_binding(
        &self,
        context: &CallerContext,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authorized, Self::Error>;
    async fn opening_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<Self::Snapshot, Self::Error>;
    async fn authorize_current_snapshot(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        snapshot: Self::Snapshot,
    ) -> Result<Self::Authorized, Self::Error>;
}

// formal: blocked — Bind opening standing to the current service, preserve standing-first refusal, and overlap only independent reads. | deferred authorization | tokio::join and the DeferredAuthorization async trait schedule the ports. opening_covers, require_standing and opening_result prove scope and refusal selection. The credential-source branch and ordered call plan are open. | standing::deferred_authorization_prefers_deferred_then_local_standing_before_snapshot
pub async fn authorize_after_deferred_standing<A: DeferredAuthorization>(
    access: &A,
    context: &CallerContext,
    credential: Option<&str>,
    target: &ResourceTarget,
    capability: ResourceCapability,
    purpose: AccessPurpose,
    deferred: Arc<DeferredOpeningStanding>,
) -> Result<A::Authorized, A::Error> {
    let covered = deferred.covers(access.standing_source(), &context.caller.subject);
    if context.credential_source == CredentialSource::Binding {
        require_available(deferred.resolve().await)?;
        if !covered {
            access
                .require_caller_standing(&context.caller.subject)
                .await?;
        }
        access.require_execution_active().await?;
        return access
            .authorize_current_binding(context, target, capability)
            .await;
    }
    // Overlap the opening standing check with the read-only opening snapshot.
    let (standing, local, snapshot) = tokio::join!(
        deferred.resolve(),
        async {
            if covered {
                Ok(())
            } else {
                access
                    .require_caller_standing(&context.caller.subject)
                    .await
            }
        },
        async {
            access.require_execution_active().await?;
            access.opening_snapshot(target).await
        },
    );
    let snapshot = crate::rules::opening_result(
        require_available(standing).map_err(A::Error::from),
        local,
        snapshot,
    )?;
    access
        .authorize_current_snapshot(context, credential, target, capability, purpose, snapshot)
        .await
}
