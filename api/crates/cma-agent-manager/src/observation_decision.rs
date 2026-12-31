//! Pure worker and telemetry projections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_decision_spec.rs");

// Linux fs/proc/task_mmu.c, task_mem: SEQ_PUT_DEC converts pages with PAGE_SHIFT - 10.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROC_KIB_BYTES: u64 = 1024;

// Rule — Scheduling waits report startup until the scheduler has taken a real turn.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures waiting_worker_rule(observed_turn, status)))]
pub fn waiting_worker_status(observed_turn: bool) -> &'static str {
    if observed_turn {
        "running"
    } else {
        "starting"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProcStatusField {
    Resident,
    Anonymous,
    File,
    Virtual,
    Threads,
}

// Rule — Select the exact known proc status field name.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures proc_status_field_rule(key, field)))]
pub fn proc_status_field(key: &str) -> Option<ProcStatusField> {
    if key == "VmRSS" {
        Some(ProcStatusField::Resident)
    } else if key == "RssAnon" {
        Some(ProcStatusField::Anonymous)
    } else if key == "RssFile" {
        Some(ProcStatusField::File)
    } else if key == "VmSize" {
        Some(ProcStatusField::Virtual)
    } else if key == "Threads" {
        Some(ProcStatusField::Threads)
    } else {
        None
    }
}

// Rule — A proc memory field has a decimal value and the exact kB unit, with no third token.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures proc_kib_rule(value, unit, extra, bytes)))]
pub fn proc_kib_bytes(value: Option<u64>, unit: &str, extra: bool) -> Option<u64> {
    match value {
        Some(value) if unit == "kB" && !extra && value <= u64::MAX / PROC_KIB_BYTES => {
            Some(value * PROC_KIB_BYTES)
        }
        _ => None,
    }
}

// Rule — A proc count field accepts exactly one decimal token.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures proc_count_rule(value, extra, count)))]
pub fn proc_count(value: Option<u64>, extra: bool) -> Option<u64> {
    if extra {
        None
    } else {
        value
    }
}

// Rule — A peak commit observation cannot fall below the current commit.
#[cfg_attr(verus_keep_ghost, verus_spec(peak => ensures allocator_peak_rule(current, measured_peak, peak)))]
pub fn coherent_peak_commit(current: u64, measured_peak: u64) -> u64 {
    if measured_peak >= current {
        measured_peak
    } else {
        current
    }
}

// Rule — Emit one only for the exact recorded error label.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures cohort_reason_rule(recorded, label, active)))]
pub fn cohort_reason_active(recorded: &str, label: &str) -> u8 {
    if recorded == label {
        1
    } else {
        0
    }
}
