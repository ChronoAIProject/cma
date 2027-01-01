//! Register warm pool wake listeners before starting a controller pass.

use std::future::{pending, Future};
use std::pin::Pin;
use tokio::sync::futures::Notified;
use tokio::sync::Notify;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("armed_wake_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WakeWait<T> {
    Registered(T),
    Never,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wake_registration_rule(source, result)))]
pub fn wake_registration<T>(source: Option<T>) -> WakeWait<T> {
    match source {
        Some(source) => WakeWait::Registered(source),
        None => WakeWait::Never,
    }
}

/// A change waiter registered before a controller pass. `notify_waiters`
/// keeps no permit, so a waiter created after the pass can miss that change.
pub struct ArmedWake<'a>(Option<Pin<Box<Notified<'a>>>>);

impl<'a> ArmedWake<'a> {
    /// Register now. Without a notifier the wait never resolves.
    // formal: core — Register only against the supplied notifier, before returning the wait. | armed_wake::wake_registration
    pub fn arm(notify: Option<&'a Notify>) -> Self {
        let wait = match wake_registration(notify) {
            WakeWait::Registered(notify) => {
                let mut notified = Box::pin(notify.notified());
                notified.as_mut().enable();
                Some(notified)
            }
            WakeWait::Never => None,
        };
        Self(wait)
    }

    /// Resolve on the first change since registration, including one already signalled.
    // formal: core — Await the registered waiter or suspend without a notifier. | armed_wake::wake_registration
    pub fn wait(self) -> impl Future<Output = ()> + use<'a> {
        let waiter = wake_registration(self.0);
        async move {
            match waiter {
                WakeWait::Registered(notified) => notified.await,
                WakeWait::Never => pending().await,
            }
        }
    }
}
