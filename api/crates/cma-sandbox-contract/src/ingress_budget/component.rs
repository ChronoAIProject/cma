//! Keep every shared payload allocation charged to its original component.

use std::{ops::Deref, sync::Arc};

use super::custody::SharedCustody;

/// Shared payload storage that retains its supplied reservation.
/// Allocations through interior mutability still need separate admission.
pub struct SharedComponentOwned<T, R> {
    // Each clone frees its payload reference before its custody reference.
    value: Arc<T>,
    storage: SharedCustody<R>,
}

impl<T, R> SharedComponentOwned<T, R> {
    /// Transfer a reservation without releasing or reacquiring it.
    // formal: no decision — Construct the original payload and retain the supplied reservation.
    pub fn initialize(reservation: R, initialize: impl FnOnce() -> T) -> Self {
        Self {
            value: Arc::new(initialize()),
            storage: SharedCustody::new(reservation),
        }
    }

    /// Borrow the reservation that backs the component allocation.
    // formal: no decision — Borrow the original reservation from its live custody.
    pub fn reservation(&self) -> &R {
        &self.storage
    }
}

impl<T, R> Clone for SharedComponentOwned<T, R> {
    // formal: no decision — Retain the same payload and the same reservation.
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            storage: self.storage.clone(),
        }
    }
}

impl<T, R> Deref for SharedComponentOwned<T, R> {
    type Target = T;

    // formal: no decision — Borrow the original payload behind the strong owner.
    fn deref(&self) -> &T {
        &self.value
    }
}

#[cfg(test)]
mod fixtures {
    pub(super) use super::super::{IngressReservation, SharedComponentOwned};
    pub(super) use std::sync::Arc;
}

#[cfg(test)]
#[path = "component_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "component_deallocation_tests.rs"]
mod deallocation_tests;
