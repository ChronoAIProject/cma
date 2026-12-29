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
use crate::rules::{opening_authorization, opening_task, OpeningAuthorization, OpeningTask};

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
    // formal: blocked — Abort the outstanding task when the scope loses its final owner. | task cancellation | tokio::sync::Mutex contains the optional JoinHandle and JoinHandle::abort cancels it. opening_task proves the exact retained task is selected when present. | standing::dropping_the_deferred_scope_aborts_its_unclaimed_task
    fn drop(&mut self) {
        if let OpeningTask::Pending(handle) = opening_task(self.task.get_mut().take()) {
            handle.abort();
        }
    }
}

impl DeferredOpeningStanding {
    // formal: core — Match both the exact standing source and the subject. | rules::opening_covers
    pub fn covers(&self, source: &Arc<dyn AccountStanding>, subject: &SubjectId) -> bool {
        crate::rules::opening_covers(Arc::ptr_eq(&self.source, source), &self.subject == subject)
    }

    // formal: blocked — Resolve at most once and publish only a successful opening. | task result | opening_task selects the exact pending task or a direct check. joined_opening and opening_to_publish prove join failure mapping and publication selection. tokio::sync::OnceCell, tokio::sync::Mutex and JoinHandle implement synchronization and polling. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    pub async fn resolve(&self) -> DeferredStandingOutcome {
        let outcome = self
            .result
            .get_or_init(|| async {
                let mut guard = self.task.lock().await;
                let OpeningTask::Pending(handle) = opening_task(guard.as_mut()) else {
                    return OpeningAccountStanding::check(&self.source, &self.subject).await;
                };
                let output = handle.await;
                *guard = None;
                crate::rules::joined_opening(output, AccountDeletionError::Unavailable)
            })
            .await
            .clone();
        if let Some(opening) = crate::rules::opening_to_publish(&outcome) {
            let _ = self.published.set(opening.clone());
        }
        outcome
    }
}

tokio::task_local! {
    static DEFERRED_OPENING_STANDING: Arc<DeferredOpeningStanding>;
}

// formal: blocked — Claim a matching in-scope subject exactly once. | scoped claim | Tokio LocalKey::try_with supplies the scoped object. claim_standing proves the subject gate and success for an unconsumed old value. AtomicBool::swap linearizes that transition. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
pub fn claim_deferred_standing(subject: &SubjectId) -> Option<Arc<DeferredOpeningStanding>> {
    DEFERRED_OPENING_STANDING
        .try_with(|deferred| {
            crate::rules::claim_standing(&deferred.subject == subject, || {
                deferred.consumed.swap(true, Ordering::SeqCst)
            })
            .then(|| deferred.clone())
        })
        .ok()
        .flatten()
}

/// Share one opening check with initial authorization. Without a pre-spawned
/// task the check starts at submission, or before returning an invalid request.
// formal: blocked — Install one opening check for the supplied future and return both results. | scoped effects | AtomicBool, Tokio OnceCell and Mutex initialize the scope. tokio::task_local::LocalKey::scope and DeferredOpeningStanding::resolve execute the future and standing check. Their sequencing and result correspondence are open. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
    let deferred = Arc::new(DeferredOpeningStanding {
        source,
        subject,
        published,
        consumed: AtomicBool::new(false),
        result: tokio::sync::OnceCell::new(),
        task: tokio::sync::Mutex::new(task),
    });
    let output = DEFERRED_OPENING_STANDING
        .scope(deferred.clone(), future)
        .await;
    let standing = deferred.resolve().await;
    (output, standing)
}

/// Await any unconsumed deferred opening standing check for `subject`
/// before performing outer idempotency writes on invalid-body paths.
// formal: blocked — Preserve the result of a matching unconsumed opening. | standing refusal | tokio::task_local and AtomicBool::swap determine whether a claim exists. require_claimed_standing proves the result with or without a resolved claim. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
pub async fn require_deferred_opening_standing(
    subject: &SubjectId,
) -> Result<(), DeferredStandingRefusal> {
    let outcome = match claim_deferred_standing(subject) {
        Some(deferred) => Some(deferred.resolve().await),
        None => None,
    };
    crate::rules::require_claimed_standing(outcome)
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

// formal: blocked — Bind opening standing to the current service, preserve standing-first refusal, and overlap only independent reads. | deferred authorization | tokio::join and the DeferredAuthorization async trait schedule the ports. opening_authorization proves the custody path and local standing requirement. opening_result proves refusal selection. The recording ports pin execution before the reads and propagate standing and execution refusals before authorization. | standing::deferred_authorization_prefers_deferred_then_local_standing_before_snapshot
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
    let require_local = match opening_authorization(
        context.credential_source == CredentialSource::Binding,
        covered,
    ) {
        OpeningAuthorization::Binding { require_local } => {
            require_available(deferred.resolve().await)?;
            if require_local {
                access
                    .require_caller_standing(&context.caller.subject)
                    .await?;
            }
            access.require_execution_active().await?;
            return access
                .authorize_current_binding(context, target, capability)
                .await;
        }
        OpeningAuthorization::Snapshot { require_local } => require_local,
    };
    // Overlap the opening standing check with the read-only opening snapshot.
    let (standing, local, snapshot) = tokio::join!(
        deferred.resolve(),
        async {
            if require_local {
                access
                    .require_caller_standing(&context.caller.subject)
                    .await
            } else {
                Ok(())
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
