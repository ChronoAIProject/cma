use std::ops::Deref;
use super::acp_mutex_policy::{mutex_backing_initialize, mutex_backing_route, MutexBackingRoute};

/// The original policy provides the retained mutex backing receipt.
pub trait MutexBackingAdmission: Sized {
    type Policy;
    type Error;
    fn platform_bytes() -> Option<usize>;
    fn reserve_backing(policy: &Self::Policy, bytes: usize) -> Result<Self, Self::Error>;
    fn unsupported_layout() -> Self::Error;
}

/// Retain the mutex backing until the mutex itself is destroyed.
pub struct BridgeMutex<T, A> {
    inner: tokio::sync::Mutex<T>,
    _storage: Option<A>,
}

impl<T, A: MutexBackingAdmission> BridgeMutex<T, A> {
    // formal: blocked — Admit native mutex backing before first-use allocation. | Tokio mutex and platform reservation | Apply the checked backing route and initialize only with the retained backing receipt. | acp_mutex_policy::actual_mutex_keeps_backing_through_drop
    pub fn new(value: T, policy: Option<&A::Policy>) -> Result<Self, A::Error> {
        let storage = match mutex_backing_route(policy.is_some(), A::platform_bytes()) {
            MutexBackingRoute::Legacy => None,
            MutexBackingRoute::Unsupported => return Err(A::unsupported_layout()),
            MutexBackingRoute::Reserve(bytes) => policy
                .map(|policy| A::reserve_backing(policy, bytes))
                .transpose()?,
        };
        let inner = tokio::sync::Mutex::new(value);
        if mutex_backing_initialize(storage.is_some()) {
            drop(inner.try_lock().expect("new mutex is uncontended"));
        }
        Ok(Self { inner, _storage: storage })
    }

    /// Inspect the same stored receipt for the original legacy allocation fixture.
    #[cfg(any(test, feature = "test-support"))]
    // formal: core | acp_mutex_policy::mutex_backing_initialize
    pub fn has_backing(&self) -> bool {
        mutex_backing_initialize(self._storage.is_some())
    }
}

impl<T, A> Deref for BridgeMutex<T, A> {
    type Target = tokio::sync::Mutex<T>;

    // formal: no decision — Borrow the original mutex without separating its backing.
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
