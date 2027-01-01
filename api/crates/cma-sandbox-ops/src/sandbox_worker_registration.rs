//! Visit the original Sandbox workers in registration order.

use crate::sandbox_worker_registration_rules::{
    sandbox_worker_registrations, SandboxWorkerRegistration,
};

// formal: blocked — Apply the original worker registrations in the proved order, omitting only absent optional workers. | shutdown registration callback | sandbox_worker_registrations | lifecycle_readiness::sandbox_worker_roster_keeps_the_original_order
pub fn register_sandbox_workers(
    inline: bool,
    capacity: bool,
    retirement: bool,
    stale: bool,
    mut register: impl FnMut(SandboxWorkerRegistration),
) {
    for worker in sandbox_worker_registrations(inline, capacity, retirement, stale)
        .into_iter()
        .flatten()
    {
        register(worker);
    }
}
