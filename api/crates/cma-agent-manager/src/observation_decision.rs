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

// Rule — Only Threads takes a bare count. Each known memory key takes a KiB value.
#[cfg_attr(verus_keep_ghost, verus_spec(record =>
    ensures proc_status_record_rule(key, tokens@, record),
))]
pub fn proc_status_record(
    key: &str,
    tokens: &[&str],
) -> Option<(ProcStatusField, Option<u64>)> {
    let field = proc_status_field(key)?;
    let value = if tokens.is_empty() {
        None
    } else {
        crate::scalar_config_decision::unsigned_decimal(tokens[0].as_bytes(), false)
    };
    let parsed = match field {
        ProcStatusField::Threads => proc_count(value, tokens.len() > 1),
        _ if tokens.len() >= 2 => proc_kib_bytes(value, tokens[1], tokens.len() > 2),
        _ => None,
    };
    Some((field, parsed))
}

// Rule — Use the live procfs status path only on Linux.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures proc_status_source_rule(os, source)))]
pub fn proc_status_source(os: &str) -> Option<&'static str> {
    if os == "linux" {
        Some("/proc/self/status")
    } else {
        None
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProcBoundary {
    Colon,
    TokenStart,
    TokenEnd,
}

// Rule — Find the first byte at or after the offset with the specified procfs boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures proc_text_boundary_rule(raw@, offset, kind, found)))]
pub fn proc_text_boundary(raw: &[u8], offset: usize, kind: ProcBoundary) -> Option<usize> {
    if offset >= raw.len() {
        return None;
    }
    let mut index = offset;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= index <= raw.len(),
            forall|i: int| offset <= i < index ==> !proc_boundary_byte(#[trigger] raw@[i], kind),
        decreases raw.len() - index,
    ))]
    while index < raw.len() {
        let byte = raw[index];
        // Rust split_ascii_whitespace uses the WHATWG ASCII whitespace set.
        // https://infra.spec.whatwg.org/#ascii-whitespace
        let space = matches!(byte, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r');
        let found = match kind {
            ProcBoundary::Colon => byte == b':',
            ProcBoundary::TokenStart => !space,
            ProcBoundary::TokenEnd => space,
        };
        if found {
            return Some(index);
        }
        index += 1;
    }
    None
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

#[derive(Default)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CohortSample<T> {
    pub attempted: T,
    pub success: bool,
    pub error: &'static str,
    pub last_good: Option<(T, String)>,
}

// Rule — Record the attempt as a unit and replace the last good sample only on success.
#[cfg_attr(verus_keep_ghost, verus_spec(sample => ensures cohort_update_rule(previous, now, result, sample)))]
pub fn cohort_update<T: Copy>(
    previous: Option<(T, String)>,
    now: T,
    result: Result<String, &'static str>,
) -> CohortSample<T> {
    match result {
        Ok(value) => CohortSample {
            attempted: now,
            success: true,
            error: "none",
            last_good: Some((now, value)),
        },
        Err(error) => CohortSample {
            attempted: now,
            success: false,
            error,
            last_good: previous,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CohortRender<'a, T> {
    pub attempted: T,
    pub success: bool,
    pub error: &'static str,
    pub success_at: T,
    pub payload: Option<&'a str>,
}

// Rule — An absent sample has no rendering. A present sample keeps its latest
// attempt and either the complete last-good observation or the supplied zero timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(render => ensures cohort_render_rule(sample, zero, render)))]
pub fn cohort_render_sample<T: Copy>(
    sample: Option<&CohortSample<T>>, zero: T,
) -> Option<CohortRender<'_, T>> {
    let sample = sample?;
    let (success_at, payload) = match &sample.last_good {
        Some((timestamp, payload)) => (*timestamp, Some(payload.as_str())),
        None => (zero, None),
    };
    Some(CohortRender {
        attempted: sample.attempted,
        success: sample.success,
        error: sample.error,
        success_at,
        payload,
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProcStatusMemory {
    pub rss_bytes: Option<u64>,
    pub rss_anon_bytes: Option<u64>,
    pub rss_file_bytes: Option<u64>,
    pub vsize_bytes: Option<u64>,
    pub threads: Option<u64>,
}

// Rule — Fold recognized proc fields in input order. A later occurrence replaces its own field.
#[cfg_attr(verus_keep_ghost, verus_spec(memory => ensures proc_status_fold_rule(fields@, memory)))]
pub fn proc_status_fold(fields: &[(ProcStatusField, Option<u64>)]) -> ProcStatusMemory {
    let mut memory = ProcStatusMemory {
        rss_bytes: None,
        rss_anon_bytes: None,
        rss_file_bytes: None,
        vsize_bytes: None,
        threads: None,
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(), proc_status_fold_rule(fields@.take(index as int), memory),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (field, value) = fields[index];
        match field {
            ProcStatusField::Resident => memory.rss_bytes = value,
            ProcStatusField::Anonymous => memory.rss_anon_bytes = value,
            ProcStatusField::File => memory.rss_file_bytes = value,
            ProcStatusField::Virtual => memory.vsize_bytes = value,
            ProcStatusField::Threads => memory.threads = value,
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = fields@.take(index as int);
            let updated = fields@.take(index + 1);
            assert(updated =~= prefix.push((field, value)));
            assert(updated.drop_last() =~= prefix);
            assert(updated.last() == (field, value));
            reveal_with_fuel(last_proc_status_field, 2);
            assert(proc_status_fold_rule(updated, memory));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(fields@.take(index as int) =~= fields@); }
    memory
}
