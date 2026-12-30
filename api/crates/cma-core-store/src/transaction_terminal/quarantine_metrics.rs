//! Active-session and cleanup-task counters and RAII guards for session quarantine.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mongodb::ClientSession;

#[derive(Default)]
pub struct QuarantineMetrics {
    pub active_retained_sessions: AtomicUsize,
    pub active_cleanup_tasks: AtomicUsize,
    peaks: Option<Peaks>,
}

#[derive(Default)]
struct Peaks {
    retained_sessions: AtomicUsize,
    cleanup_tasks: AtomicUsize,
}

impl QuarantineMetrics {
    pub fn tracking_peaks() -> Self {
        Self {
            peaks: Some(Peaks::default()),
            ..Self::default()
        }
    }

    pub fn peak_retained_sessions(&self) -> Option<usize> {
        self.peaks
            .as_ref()
            .map(|peaks| peaks.retained_sessions.load(Ordering::SeqCst))
    }

    pub fn peak_cleanup_tasks(&self) -> Option<usize> {
        self.peaks
            .as_ref()
            .map(|peaks| peaks.cleanup_tasks.load(Ordering::SeqCst))
    }

    fn record_add(active: &AtomicUsize, peak: Option<&AtomicUsize>) {
        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(peak) = peak {
            peak.fetch_max(current, Ordering::SeqCst);
        }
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
            metrics.peaks.as_ref().map(|peaks| &peaks.retained_sessions),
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
            metrics.peaks.as_ref().map(|peaks| &peaks.cleanup_tasks),
        );
        Self(metrics)
    }
}

impl Drop for CleanupTaskGuard {
    fn drop(&mut self) {
        self.0.active_cleanup_tasks.fetch_sub(1, Ordering::SeqCst);
    }
}
