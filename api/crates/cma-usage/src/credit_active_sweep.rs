//! Decisions for polling active payers and paging their Sandbox targets.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credit_active_sweep_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditOwnerPoll<W> {
    Refresh,
    Drain(W),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditOwnerPage {
    Resume(String),
    Restart { delay_seconds: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditPauseProgress {
    Admitted,
    PendingDrain,
    TargetChanged,
    StandingUnconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_owner_poll_mode_rule(worker, result),
))]
pub fn credit_owner_poll_mode<W>(worker: Option<W>) -> CreditOwnerPoll<W> {
    match worker {
        Some(worker) => CreditOwnerPoll::Drain(worker),
        None => CreditOwnerPoll::Refresh,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_owner_poll_next_rule(next, result),
))]
pub fn credit_owner_poll_next(next: Option<String>) -> CreditOwnerPage {
    match next {
        Some(cursor) => CreditOwnerPage::Resume(cursor),
        None => CreditOwnerPage::Restart { delay_seconds: 30 },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_sweep_fresh_rule(restriction, result),
))]
pub fn credit_sweep_fresh<T>(restriction: Option<&T>) -> bool {
    restriction.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_sweep_progress_rule(progress, result),
))]
pub fn credit_sweep_progress(progress: CreditPauseProgress) -> bool {
    !matches!(progress, CreditPauseProgress::StandingUnconfirmed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_target_generation_rule(generation, result),
))]
pub fn credit_target_generation(generation: Option<u64>) -> Option<u64> {
    match generation {
        Some(generation) if generation > 0 => Some(generation),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreditTargetScan {
    scanned: u64,
    tail: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credit_target_scan_start_rule(&result),
))]
pub fn start_credit_target_scan() -> CreditTargetScan {
    CreditTargetScan {
        scanned: 0,
        tail: None,
    }
}

impl CreditTargetScan {
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        credit_target_scan_row_rule(old(self), final(self), id),
    ))]
    pub fn record(&mut self, id: String) {
        self.scanned = self.scanned.saturating_add(1);
        self.tail = Some(id);
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        credit_target_next_rule(&self, limit, result),
    ))]
    pub fn next(self, limit: u64) -> Option<String> {
        if self.scanned == limit {
            self.tail
        } else {
            None
        }
    }
}
