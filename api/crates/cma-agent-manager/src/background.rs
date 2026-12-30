//! Shared admission for optional Mongo work. Foreground work never waits here.
use std::sync::{Arc, LazyLock, Mutex};

use axum::{extract::Request, middleware::Next, response::Response};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::background_decision::{
    acquire_foreground, background_capacity_valid, release_foreground, shared_enter_allowed,
};

mod work;
pub use work::BackgroundWork;
mod reservation;
use reservation::Reservation;

const BACKGROUND_CONCURRENCY: usize = 2;
static SHARED: LazyLock<Arc<BackgroundBudget>> = LazyLock::new(BackgroundBudget::new);

#[derive(Default)]
struct Priority {
    foreground: usize,
    reserved: usize,
}

pub struct BackgroundBudget {
    slots: Arc<Semaphore>,
    priority: Mutex<Priority>,
    capacity: usize,
    _reservation: Option<Reservation>,
}

impl BackgroundBudget {
    // formal: blocked — Construct the default Tokio budget with the configured capacity. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    pub fn new() -> Arc<Self> {
        Self::with_concurrency(BACKGROUND_CONCURRENCY)
    }

    // formal: blocked — Build the Tokio semaphore after background_capacity_valid accepts its capacity. | background_boundary::zero_capacity_is_refused_before_starting_work
    pub fn with_concurrency(capacity: usize) -> Arc<Self> {
        assert!(
            background_capacity_valid(capacity),
            "background work needs progress capacity"
        );
        Arc::new(Self {
            slots: Arc::new(Semaphore::new(capacity)),
            priority: Mutex::new(Priority::default()),
            capacity,
            _reservation: None,
        })
    }

    // formal: blocked — Tokio semaphore effects apply the proved foreground gate. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    fn try_enter(&self) -> Option<OwnedSemaphorePermit> {
        let priority = self.priority.lock().unwrap();
        // While foreground work runs, admit at most one new background chain.
        // Existing work is not preempted: its durable effect may be uncertain.
        // A reserved lane owns its capacity separately; count only unreserved
        // slots here so foreground traffic still permits one shared chain.
        // Only reserve and its drop modify reserved capacity under this lock.
        if !shared_enter_allowed(
            self.capacity,
            priority.reserved,
            priority.foreground,
            self.slots.available_permits(),
        ) {
            return None;
        }
        self.slots.clone().try_acquire_owned().ok()
    }

    // formal: blocked — Apply acquire_foreground under the lock before constructing the guard. | foreground_guard_counts_each_acquisition_and_release
    pub fn foreground(self: &Arc<Self>) -> Foreground {
        let mut priority = self.priority.lock().unwrap();
        priority.foreground =
            acquire_foreground(priority.foreground).expect("foreground guard count overflow");
        drop(priority);
        Foreground(self.clone())
    }
}

pub struct Foreground(Arc<BackgroundBudget>);
impl Drop for Foreground {
    // formal: blocked — Apply release_foreground under the lock while destroying the guard. | foreground_guard_counts_each_acquisition_and_release
    fn drop(&mut self) {
        let mut priority = self.0.priority.lock().unwrap();
        priority.foreground =
            release_foreground(priority.foreground).expect("foreground guard count underflow");
    }
}

// formal: blocked — Clone the shared budget through LazyLock. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
pub fn shared() -> Arc<BackgroundBudget> {
    SHARED.clone()
}

// formal: blocked — Hold the foreground guard through Axum response construction. | background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
pub async fn interactive_request(request: Request, next: Next) -> Response {
    let _priority = shared().foreground();
    // Release after response construction, not the lifetime of an SSE body.
    next.run(request).await
}

#[cfg(test)]
mod reservation_tests;
#[cfg(test)]
mod tests;
