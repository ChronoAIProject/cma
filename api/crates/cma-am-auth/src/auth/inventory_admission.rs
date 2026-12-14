//! Bound and spread distinct bearer verifications from concurrent reads.
use std::{sync::Mutex, time::Duration};
use tokio::sync::Notify;

use super::{
    identity_retry::{capacity_failure, MAX_VERIFICATIONS},
    verification_error::VerificationFailure,
};

const END_MS: u64 = 2500;
pub(super) fn max_delay(profile: bool) -> Duration {
    Duration::from_millis(END_MS) * verification_calls(profile)
}

fn verification_calls(profile: bool) -> u32 {
    1 + u32::from(profile)
}

const SMALL_BATCH: usize = 8;
// Read leaders include both paced callers and the batch doing live checks.
pub(super) const MAX_INVENTORY: usize = 2 * MAX_VERIFICATIONS;
const START_MS: u64 = END_MS * SMALL_BATCH as u64 / MAX_INVENTORY as u64;

#[derive(Default)]
struct Demand {
    active: [usize; 2],
    finished_first: Option<usize>,
}

impl Demand {
    fn small_batch(&self) -> bool {
        let [reads, profiles] = self.active;
        reads + 2 * profiles <= SMALL_BATCH
    }
}

#[derive(Default)]
pub(super) struct InventoryAdmission {
    demand: Mutex<Demand>,
    uncongested: Notify,
}

pub(super) struct InventoryPermit<'a> {
    gate: &'a InventoryAdmission,
    group: usize,
    first: bool,
}

impl Drop for InventoryPermit<'_> {
    fn drop(&mut self) {
        let mut demand = self.gate.demand.lock().expect("inventory demand");
        demand.active[self.group] -= 1;
        if self.first {
            demand.finished_first = Some(self.group);
        }
        if demand.small_batch() {
            drop(demand);
            self.gate.uncongested.notify_waiters();
        }
    }
}

impl InventoryAdmission {
    pub(super) async fn admit(
        &self,
        expedited: &Notify,
        profile: bool,
    ) -> Result<InventoryPermit<'_>, VerificationFailure> {
        let finished = self.uncongested.notified();
        // Ordinary and profile reads share capacity, but use different time
        // windows. Ranking them together bunches requests when their order varies.
        let group = usize::from(profile);
        let (first, position) = {
            let mut demand = self.demand.lock().expect("inventory demand");
            let active = demand.active.iter().sum::<usize>();
            if active >= MAX_INVENTORY {
                drop(demand);
                return Err(capacity_failure());
            }
            if active == 0 {
                demand.finished_first = None;
            }
            demand.active[group] += 1;
            (active == 0, demand.active[group])
        };
        let permit = InventoryPermit {
            gate: self,
            group,
            first,
        };
        if !first {
            // Only an isolated leader starts immediately. A small batch may
            // follow its first completion, but never flush the tail of a burst.
            let start = tokio::time::Instant::now();
            tokio::select! {
                _ = expedited.notified() => {},
                _ = async {
                    let _ = tokio::time::timeout(Duration::from_millis(START_MS), finished).await;
                    let slots = {
                        let demand = self.demand.lock().expect("inventory demand");
                        if demand.small_batch() {
                            return;
                        }
                        // The first leader may have completed during admission.
                        // Preserve its position only in its own group.
                        let first = usize::from(demand.finished_first == Some(group));
                        (demand.active[group] + first).max(position)
                    };
                    let offset = (END_MS - START_MS) * position as u64 / slots as u64;
                    let delay = Duration::from_millis(START_MS + offset) * verification_calls(profile);
                    tokio::time::sleep_until(start + delay).await;
                } => {},
            }
        }
        Ok(permit)
    }
}
