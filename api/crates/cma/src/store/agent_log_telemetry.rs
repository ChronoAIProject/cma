//! The process-wide totals of complete Agent log scans and their periodic report.
use super::cooperative_budget::Policy;
use super::execution_sections::{Clock, SectionStats};
#[cfg(test)]
use cma_core_store::agent_log_storage::scan_telemetry::caller::CALLERS;
use cma_core_store::agent_log_storage::scan_telemetry::Counters;
use std::sync::{Arc, LazyLock};

pub(super) use cma_core_store::agent_log_storage::scan_telemetry::{Scan, ScanCaller};

static COUNTERS: LazyLock<Arc<Counters>> = LazyLock::new(new_counters);
// formal: no decision — Start every total at zero.
fn new_counters() -> Arc<Counters> {
    Arc::new(Counters::observed_by(scan_ended))
}
fn counters() -> Arc<Counters> {
    #[cfg(test)]
    if let Ok(counters) = TEST_COUNTERS.try_with(Arc::clone) {
        return counters;
    }
    Arc::clone(&COUNTERS)
}
fn scan_ended(execution: SectionStats, yields: u64) {
    #[cfg(test)]
    if let Ok(samples) = TEST_EXECUTION.try_with(Arc::clone) {
        samples.lock().unwrap().push((execution, yields));
    }
    let _ = (execution, yields);
}

// formal: no decision — Start one scan on the totals of this process.
pub(super) fn scan(caller: ScanCaller) -> Scan {
    Scan::new(counters(), caller)
}
// formal: no decision — Start one scan with the caller's budget and clock.
pub(super) fn scan_with_clock<C: Clock>(caller: ScanCaller, policy: Policy, clock: C) -> Scan<C> {
    Scan::from_parts(counters(), caller, policy, clock)
}
pub(crate) fn emit() {
    super::agent_log_integrity::fleet::telemetry::emit();
    counters().emit();
}

#[cfg(test)]
tokio::task_local! { static TEST_COUNTERS: Arc<Counters>; }
#[cfg(test)]
pub(in crate::store) async fn isolated_test<F: std::future::Future>(future: F) -> F::Output {
    TEST_COUNTERS.scope(new_counters(), future).await
}
#[cfg(test)]
pub(in crate::store) fn snapshot(caller: ScanCaller, success: bool) -> [u64; 4] {
    counters().snapshot(caller, success)
}
#[cfg(test)]
pub(in crate::store) fn snapshot_all() -> [u64; 4] {
    let mut total = [0; 4];
    for caller in CALLERS {
        for success in [false, true] {
            for (sum, value) in total.iter_mut().zip(snapshot(caller, success)) {
                *sum += value;
            }
        }
    }
    total
}
#[cfg(test)]
pub(crate) fn record_all_execution_callers_for_test() {
    let counters = Arc::new(Counters::default());
    for caller in CALLERS {
        for complete in [false, true] {
            let mut scan = Scan::new(Arc::clone(&counters), caller);
            scan.document(1);
            if complete {
                scan.complete();
            }
        }
    }
}
#[cfg(test)]
#[path = "agent_log_telemetry_tests.rs"]
mod tests;

#[cfg(test)]
tokio::task_local! {
    static TEST_EXECUTION: Arc<std::sync::Mutex<Vec<(SectionStats, u64)>>>;
}
#[cfg(test)]
pub(in crate::store) async fn recorded_execution<F: std::future::Future>(
    future: F,
) -> (F::Output, Vec<(SectionStats, u64)>) {
    let samples = Arc::new(std::sync::Mutex::new(Vec::new()));
    let output = TEST_EXECUTION.scope(samples.clone(), future).await;
    let measured = samples.lock().unwrap().clone();
    (output, measured)
}
