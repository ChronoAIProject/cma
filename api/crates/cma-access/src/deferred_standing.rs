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
    // formal: blocked — Abort the outstanding task when the scope loses its final owner. | task cancellation | Tokio join-handle cancellation and ownership are outside the verifier. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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

    // formal: blocked — Resolve at most once and publish only a successful opening. | task result | Tokio OnceCell, locking, cancellation and JoinHandle effects are unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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

    // formal: blocked — Return true only to the first claimant. | atomic claim | The operational atomic-swap contract is unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
    fn claim_once(&self) -> bool {
        !self.consumed.swap(true, Ordering::SeqCst)
    }
}

tokio::task_local! {
    static DEFERRED_OPENING_STANDING: Arc<DeferredOpeningStanding>;
}

// formal: blocked — Claim a matching in-scope subject exactly once. | scoped claim | Tokio task-local and atomic behavior are unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
// formal: blocked — Install one opening check for the supplied future and return both results. | scoped effects | The ordering of scope execution, joining and result publication is unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
// formal: blocked — Preserve the result of a matching unconsumed opening. | standing refusal | The ordered calls and results across the async ports are unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
// formal: blocked — Borrow a matching source and subject without claiming it. | scoped observation | The scoped lookup and delayed future resolution are unproved. | standing::deferred_scope_preserves_denial_order_and_does_not_publish_it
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
