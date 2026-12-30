//! Synchronous constructors for the suspended admission's large futures.
//! Each builds its future in its own frame and moves it to the heap before
//! the caller polls it, so the awaiting frame reserves neither the
//! construction temporary nor the future's state. Boxing inside the async
//! caller would still reserve the construction temporary on that stack.
use super::*;
use futures_util::future::BoxFuture;

/// The admission transaction body, built before the retry loop polls it.
pub(super) fn apply<'a, 's: 'a>(
    store: &'a MongoSandboxStore,
    request: &'a RetainedSuspendedReopenRequest,
    admitted_at: Result<i64, SandboxStoreError>,
    credit: Option<&'a CreditPreflight>,
    scope: TransactionScope<'s>,
) -> BoxFuture<'a, Result<Applied, ApplyError>> {
    Box::pin(apply_transaction(
        store,
        request,
        admitted_at,
        credit,
        scope,
    ))
}

/// The eligibility view, read through a short reborrow of the same scope.
pub(super) fn retained_reopen_view<'a, 's>(
    scope: &'a mut TransactionScope<'s>,
    store: &'a MongoSandboxStore,
    id: &'a SandboxId,
    path: RetainedReopenPath,
    policy: IntegrityFailurePolicy,
) -> BoxFuture<'a, Result<(RetainedReopenSnapshot, u64), ApplyError>> {
    Box::pin(scope.retained_reopen_view(store, id, path, policy))
}
