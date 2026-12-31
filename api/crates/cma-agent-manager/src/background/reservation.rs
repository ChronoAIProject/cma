//! Partition an existing budget without increasing its total concurrency.
use super::*;
use crate::background_reservation::{reservation_plan, reservation_release};

pub(super) struct Reservation {
    parent: Arc<BackgroundBudget>,
    permit: Option<OwnedSemaphorePermit>,
}

impl BackgroundBudget {
    /// Reserve before workers start. Busy or invalid reservations fail closed;
    /// they must never fall back to a lane that can still starve recovery.
    // formal: blocked — Acquire Tokio permits before committing the proved reservation plan. | reservations_leave_one_shared_slot_until_a_lane_drops
    pub fn reserve(self: &Arc<Self>, capacity: usize) -> Option<Arc<Self>> {
        let mut priority = self.priority.lock().unwrap();
        let (count, next_reserved) = reservation_plan(self.capacity, priority.reserved, capacity)?;
        let permit = self.slots.clone().try_acquire_many_owned(count).ok()?;
        priority.reserved = next_reserved;
        let mut lane = Self::with_concurrency(capacity);
        Arc::get_mut(&mut lane).unwrap()._reservation = Some(Reservation {
            parent: self.clone(),
            permit: Some(permit),
        });
        Some(lane)
    }
}

impl Drop for Reservation {
    // formal: blocked — Apply reservation_release to the owned Tokio permit's count and release it under the same lock. | reservations_leave_one_shared_slot_until_a_lane_drops
    fn drop(&mut self) {
        // Return capacity and its foreground accounting under the same lock.
        // Work clones keep this reservation alive through the final attempt.
        let mut priority = self.parent.priority.lock().unwrap();
        let permit = self.permit.take().unwrap();
        priority.reserved = reservation_release(priority.reserved, permit.num_permits())
            .expect("background reservation count underflow");
        drop(permit);
    }
}
