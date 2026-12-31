//! Build retained reopen futures in a separate frame before polling them.

use std::future::Future;

use futures_util::future::BoxFuture;

/// Construct and pin the large future before the awaiting frame polls it.
/// Boxing an already constructed future at the call site would still place
/// the construction temporary on the awaiting stack.
#[inline(never)]
// formal: no decision — Construct the supplied future in this frame and pin it without polling.
pub fn box_retained_reopen<'a, F>(build: impl FnOnce() -> F) -> BoxFuture<'a, F::Output>
where
    F: Future + Send + 'a,
{
    Box::pin(build())
}
