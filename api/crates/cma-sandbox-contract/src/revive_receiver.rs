//! The one-use transport scope of an admitted Revive.

use std::{future::Future, pin::Pin};

/// Holds transport reservations while the caller proves custody and sends Reopen.
pub trait PreparedReviveScope: Send {
    fn run<'a>(
        self: Box<Self>,
        operation: Pin<&'a mut (dyn Future<Output = ()> + Send)>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}
