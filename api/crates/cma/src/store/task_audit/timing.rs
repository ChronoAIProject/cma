use super::Result;
use std::time::Duration;
use tokio::time::{timeout, Instant};

const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
pub(super) enum Phase {
    IndexCheck,
    SnapshotSetup,
    AdmissionCount,
    AdmissionCursor,
    TerminalEvidence,
    ReportAssembly,
    IndexRecheck,
    TransactionAbort,
}

pub(super) struct SampleTiming {
    started: Instant,
    phase_started: Instant,
    active: Phase,
    elapsed_ms: [Option<u64>; Phase::TransactionAbort as usize + 1],
}

impl SampleTiming {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            phase_started: now,
            active: Phase::IndexCheck,
            elapsed_ms: [None; Phase::TransactionAbort as usize + 1],
        }
    }

    fn record_elapsed(&mut self, now: Instant) {
        self.elapsed_ms[self.active as usize] = Some((now - self.phase_started).as_millis() as u64);
    }

    pub(super) fn enter(&mut self, phase: Phase) {
        let now = Instant::now();
        self.record_elapsed(now);
        self.active = phase;
        self.phase_started = now;
    }

    fn log(mut self, outcome: &'static str) {
        let now = Instant::now();
        self.record_elapsed(now);
        tracing::info!(
            parent: None,
            event = "task_audit_sample_timing",
            outcome,
            last_phase = ?self.active,
            elapsed_ms = (now - self.started).as_millis() as u64,
            index_check_ms = self.elapsed_ms[Phase::IndexCheck as usize],
            snapshot_setup_ms = self.elapsed_ms[Phase::SnapshotSetup as usize],
            admission_count_ms = self.elapsed_ms[Phase::AdmissionCount as usize],
            admission_cursor_ms = self.elapsed_ms[Phase::AdmissionCursor as usize],
            terminal_evidence_ms = self.elapsed_ms[Phase::TerminalEvidence as usize],
            report_assembly_ms = self.elapsed_ms[Phase::ReportAssembly as usize],
            index_recheck_ms = self.elapsed_ms[Phase::IndexRecheck as usize],
            transaction_abort_ms = self.elapsed_ms[Phase::TransactionAbort as usize],
            "Task audit sample timing"
        );
    }
}

pub(super) async fn sample<T>(run: impl AsyncFnOnce(&mut SampleTiming) -> Result<T>) -> Result<T> {
    // Keep the timing state outside the future the deadline cancels.
    let mut timing = SampleTiming::new();
    let result = timeout(DEADLINE, run(&mut timing)).await;
    timing.log(match &result {
        Ok(Ok(_)) => "success",
        Ok(Err(reason)) => reason,
        Err(_) => "timeout",
    });
    result.map_err(|_| "timeout")?
}
