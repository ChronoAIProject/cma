//! Active-session and cleanup-task counters and RAII guards for session quarantine.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mongodb::ClientSession;

#[derive(Default)]
pub(super) struct QuarantineMetrics {
    pub(super) active_retained_sessions: AtomicUsize,
    pub(super) active_cleanup_tasks: AtomicUsize,
    #[cfg(test)]
    pub(super) peak_retained_sessions: AtomicUsize,
    #[cfg(test)]
    pub(super) peak_cleanup_tasks: AtomicUsize,
}

impl QuarantineMetrics {
    fn record_add(active: &AtomicUsize, #[cfg(test)] peak: &AtomicUsize) {
        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
        #[cfg(test)]
        peak.fetch_max(current, Ordering::SeqCst);
        #[cfg(not(test))]
        let _ = current;
    }
}

pub(super) struct RetainedSession {
    session: Option<ClientSession>,
    metrics: Arc<QuarantineMetrics>,
}

impl RetainedSession {
    pub(super) fn new(session: ClientSession, metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_retained_sessions,
            #[cfg(test)]
            &metrics.peak_retained_sessions,
        );
        Self {
            session: Some(session),
            metrics,
        }
    }

    pub(super) fn take_session(&mut self) -> Option<ClientSession> {
        self.session.take()
    }
}

impl Drop for RetainedSession {
    fn drop(&mut self) {
        drop(self.session.take());
        self.metrics
            .active_retained_sessions
            .fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) struct CleanupTaskGuard(Arc<QuarantineMetrics>);

impl CleanupTaskGuard {
    pub(super) fn new(metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_cleanup_tasks,
            #[cfg(test)]
            &metrics.peak_cleanup_tasks,
        );
        Self(metrics)
    }
}

impl Drop for CleanupTaskGuard {
    fn drop(&mut self) {
        self.0.active_cleanup_tasks.fetch_sub(1, Ordering::SeqCst);
    }
}
