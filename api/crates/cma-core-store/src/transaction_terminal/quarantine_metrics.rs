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
    // formal: blocked — Start both peaks at zero. | standard atomics | The counters are library state. | quarantine_peaks_track_guard_lifetimes_only_when_enabled
    pub fn tracking_peaks() -> Self {
        Self {
            peaks: Some(Peaks::default()),
            ..Self::default()
        }
    }

    // formal: blocked — Read the most sessions retained at one time. | standard atomics | Without tracking there is no peak. | isolated_sessions::a_retained_session_is_counted_until_its_guard_is_dropped
    pub fn peak_retained_sessions(&self) -> Option<usize> {
        self.peaks
            .as_ref()
            .map(|peaks| peaks.retained_sessions.load(Ordering::SeqCst))
    }

    // formal: blocked — Read the most cleanup tasks run at one time. | standard atomics | Without tracking there is no peak. | quarantine_peaks_track_guard_lifetimes_only_when_enabled
    pub fn peak_cleanup_tasks(&self) -> Option<usize> {
        self.peaks
            .as_ref()
            .map(|peaks| peaks.cleanup_tasks.load(Ordering::SeqCst))
    }

    // formal: blocked — Count one more and keep the largest count. | standard atomics | The library adds and keeps the larger value in one step each. | quarantine_peaks_track_guard_lifetimes_only_when_enabled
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
    // formal: blocked — Keep the session and count it. | MongoDB session and standard atomics | No choice here. | isolated_sessions::a_retained_session_is_counted_until_its_guard_is_dropped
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

    // formal: blocked — Give the session away once. | MongoDB session | The option is empty afterwards. | isolated_sessions::a_retained_session_is_counted_until_its_guard_is_dropped
    pub fn take_session(&mut self) -> Option<ClientSession> {
        self.session.take()
    }
}

impl Drop for RetainedSession {
    // formal: blocked — Drop a kept session before it leaves the count. | MongoDB session and standard atomics | No choice here. | isolated_sessions::a_retained_session_is_counted_until_its_guard_is_dropped
    fn drop(&mut self) {
        drop(self.session.take());
        self.metrics
            .active_retained_sessions
            .fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct CleanupTaskGuard(Arc<QuarantineMetrics>);

impl CleanupTaskGuard {
    // formal: blocked — Count the running cleanup task. | standard atomics | No choice here. | quarantine_peaks_track_guard_lifetimes_only_when_enabled
    pub fn new(metrics: Arc<QuarantineMetrics>) -> Self {
        QuarantineMetrics::record_add(
            &metrics.active_cleanup_tasks,
            metrics.peaks.as_ref().map(|peaks| &peaks.cleanup_tasks),
        );
        Self(metrics)
    }
}

impl Drop for CleanupTaskGuard {
    // formal: blocked — Take the finished cleanup task off the count. | standard atomics | No choice here. | quarantine_peaks_track_guard_lifetimes_only_when_enabled
    fn drop(&mut self) {
        self.0.active_cleanup_tasks.fetch_sub(1, Ordering::SeqCst);
    }
}
