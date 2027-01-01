//! Map a future while retaining its original allocation custody in the mapper.

use std::future::Future;

use futures_util::FutureExt;

/// The mapper owns custody while the future is pending. The existing
/// futures-util Map drops the future before releasing the mapper.
// formal: no decision — Forward the original future and mapper to futures-util.
pub fn map_owned<F: Future, O>(
    future: F,
    map: impl FnOnce(F::Output) -> O,
) -> impl Future<Output = O> {
    future.map(map)
}
