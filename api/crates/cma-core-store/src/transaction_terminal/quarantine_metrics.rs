//! Active-session and cleanup-task counters and RAII guards for session quarantine.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mongodb::ClientSession;

#[derive(Default)]
pub struct QuarantineMetrics {
    pub active_retained_sessions: AtomicUsize,
    pub active_cleanup_tasks: AtomicUsize,
    #[cfg(any(test, feature = "test-support"))]
    pub peak_retained_sessions: AtomicUsize,
    #[cfg(any(test, feature = "test-support"))]
    pub peak_cleanup_tasks: AtomicUsize,
}

impl QuarantineMetrics {
    fn record_add(
        active: &AtomicUsize,
        #[cfg(any(test, feature = "test-support"))] peak: &AtomicUsize,
    ) {
        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
        #[cfg(any(test, feature = "test-support"))]
        peak.fetch_max(current, Ordering::SeqCst);
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = current;
    }
}

pub struct RetainedSession {
    session: Option<ClientSession>,
    metrics: Arc<QuarantineMetrics>,
}

impl RetainedSession {
    pub fn new(session: ClientSession, metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_retained_sessions,
            #[cfg(any(test, feature = "test-support"))]
            &metrics.peak_retained_sessions,
        );
        Self {
            session: Some(session),
            metrics,
        }
    }

    pub fn take_session(&mut self) -> Option<ClientSession> {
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

pub struct CleanupTaskGuard(Arc<QuarantineMetrics>);

impl CleanupTaskGuard {
    pub fn new(metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_cleanup_tasks,
            #[cfg(any(test, feature = "test-support"))]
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
