//! In-process `/proc/self/status` and `mimalloc` memory sampling.
//!
//! Allocator sampling reads directly from the linked `mimalloc` global
//! allocator without allocating, and `/proc/self/status` parsing degrades
//! field-by-field to `None` when absent or malformed.

use crate::observation_decision::{
    coherent_peak_commit, proc_status_fold, proc_status_record, proc_status_source,
    proc_text_boundary, ProcBoundary,
};
use mimalloc as _;

#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub use crate::observation_decision::ProcStatusMemory;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AllocatorMemorySnapshot {
    pub current_rss_bytes: u64,
    pub current_commit_bytes: u64,
    pub peak_commit_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProcessMemorySnapshot {
    pub proc_status: ProcStatusMemory,
    pub allocator: AllocatorMemorySnapshot,
}

pub trait ProcessMemoryProbe {
    fn snapshot(&self) -> ProcessMemorySnapshot;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LiveProcessMemoryProbe;

impl ProcessMemoryProbe for LiveProcessMemoryProbe {
    // formal: blocked — Read the live proc and allocator samples for the public snapshot. | observation_boundary::process_snapshot_reports_coherent_commit
    fn snapshot(&self) -> ProcessMemorySnapshot {
        ProcessMemorySnapshot {
            proc_status: read_proc_status(),
            allocator: sample_allocator_memory(),
        }
    }
}

// formal: core — Use the proved field and token boundaries before reducing the procfs records. | observation_decision::proc_status_fold
fn parse_proc_status(text: &str) -> ProcStatusMemory {
    let fields: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let raw = line.as_bytes();
            let separator = proc_text_boundary(raw, 0, ProcBoundary::Colon)?;
            let key = &line[..separator];
            let mut offset = separator + 1;
            let mut tokens = Vec::new();
            while let Some(start) = proc_text_boundary(raw, offset, ProcBoundary::TokenStart) {
                let end = proc_text_boundary(raw, start, ProcBoundary::TokenEnd).unwrap_or(line.len());
                // Each internal bound abuts an ASCII colon or whitespace byte.
                tokens.push(&line[start..end]);
                offset = end;
            }
            proc_status_record(key, &tokens)
        })
        .collect();
    proc_status_fold(&fields)
}

// formal: core — Read the proved platform-specific status source and use the default sample for a read failure. | observation_decision::proc_status_source
fn read_proc_status() -> ProcStatusMemory {
    if let Some(source) = proc_status_source(std::env::consts::OS) {
        std::fs::read_to_string(source)
            .map(|text| parse_proc_status(&text))
            .unwrap_or_default()
    } else {
        ProcStatusMemory::default()
    }
}

unsafe extern "C" {
    fn mi_process_info(
        elapsed_msecs: *mut usize,
        user_msecs: *mut usize,
        system_msecs: *mut usize,
        current_rss: *mut usize,
        peak_rss: *mut usize,
        current_commit: *mut usize,
        peak_commit: *mut usize,
        page_faults: *mut usize,
    );
}

/// Samples current RSS and committed-memory counters from the linked `mimalloc`
/// global allocator (`libmimalloc-sys` compiles `mi_process_info` into `stats.c`).
// formal: blocked — Read allocator counters through FFI and apply the proved coherent peak projection. | observation_boundary::process_snapshot_reports_coherent_commit
pub fn sample_allocator_memory() -> AllocatorMemorySnapshot {
    let mut current_rss: usize = 0;
    let mut current_commit: usize = 0;
    let mut peak_commit: usize = 0;
    // SAFETY: `cma` links `libmimalloc-sys` via `#[global_allocator]`, which
    // compiles `mi_process_info` unconditionally into its static library. Every
    // pointer parameter is null-checked by `mi_process_info`, and the non-null
    // pointers reference initialized local `usize` (`size_t`) slots for this call.
    unsafe {
        mi_process_info(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut current_rss,
            std::ptr::null_mut(),
            &mut current_commit,
            &mut peak_commit,
            std::ptr::null_mut(),
        );
    }
    let current_commit_bytes = current_commit as u64;
    // `mi_process_info` loads `current` and `peak` via separate relaxed atomics.
    let peak_commit_bytes = coherent_peak_commit(current_commit_bytes, peak_commit as u64);
    AllocatorMemorySnapshot {
        current_rss_bytes: current_rss as u64,
        current_commit_bytes,
        peak_commit_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_malformed_field_replaces_only_its_own_value() {
        let status = "VmRSS: 8 kB\nThreads: 6\nVmRSS: invalid\nVmRSS 4 kB\nOther: 5 kB\nRssAnon: 2 kB";
        let memory = parse_proc_status(status);
        assert_eq!(memory.rss_bytes, None);
        assert_eq!(memory.rss_anon_bytes, Some(2_048));
        assert_eq!(memory.threads, Some(6));
    }

    #[test]
    fn parse_proc_status_extracts_all_memory_and_thread_fields() {
        let fixture = "\
Name:\tcma
Umask:\t0022
State:\tS (sleeping)
VmPeak:\t  412345 kB
VmSize:\t  398212 kB
VmLck:\t       0 kB
VmHWM:\t  154320 kB
VmRSS:\t  148204 kB
RssAnon:\t  120412 kB
RssFile:\t   27792 kB
RssShmem:\t       0 kB
Threads:\t14
Cpus_allowed_list:\t0-3
";
        assert_eq!(
            parse_proc_status(fixture),
            ProcStatusMemory {
                rss_bytes: Some(148_204 * 1024),
                rss_anon_bytes: Some(120_412 * 1024),
                rss_file_bytes: Some(27_792 * 1024),
                vsize_bytes: Some(398_212 * 1024),
                threads: Some(14),
            }
        );
    }

    #[test]
    fn parse_proc_status_handles_empty_partial_and_boundary_inputs() {
        assert_eq!(parse_proc_status(""), ProcStatusMemory::default());

        let max_kib = u64::MAX / 1024;
        let partial = format!("VmRSS:\t0 kB\nVmSize:\t{max_kib} kB\nThreads:\t1\n");
        assert_eq!(
            parse_proc_status(&partial),
            ProcStatusMemory {
                rss_bytes: Some(0),
                rss_anon_bytes: None,
                rss_file_bytes: None,
                vsize_bytes: Some(max_kib * 1024),
                threads: Some(1),
            }
        );
    }

    #[test]
    fn parse_proc_status_rejects_malformed_units_signs_overflows_and_garbage() {
        let overflow_kib = (u64::MAX / 1024) + 1;
        let cases = [
            "VmRSS:\t128 MB\n",
            "VmRSS:\t128 kb\n",
            "VmRSS:\t128\n",
            "VmRSS:\t128 kB extra\n",
            "VmRSS:\t-16 kB\n",
            "VmRSS:\t+16 kB\n",
            "VmRSS:\tabc kB\n",
            "VmRSS:\t99999999999999999999999999999 kB\n",
            "Threads:\t-2\n",
            "Threads:\t+2\n",
            "Threads:\t4 threads\n",
            "Threads:\t99999999999999999999999999999\n",
            "garbage line without colon\n",
        ];
        for case in cases {
            assert_eq!(
                parse_proc_status(case),
                ProcStatusMemory::default(),
                "{case}"
            );
        }

        let mixed = format!(
            "garbage\nVmRSS:\t{overflow_kib} kB\nRssAnon:\t-5 kB\nRssFile:\t64 kB\nVmSize:\t10 MB\nThreads:\t8\n"
        );
        assert_eq!(
            parse_proc_status(&mixed),
            ProcStatusMemory {
                rss_bytes: None,
                rss_anon_bytes: None,
                rss_file_bytes: Some(64 * 1024),
                vsize_bytes: None,
                threads: Some(8),
            }
        );
    }

    #[test]
    fn live_allocator_memory_sample_reports_committed_bytes() {
        let buffer = std::hint::black_box(vec![1_u8; 64 * 1024]);
        let snapshot = sample_allocator_memory();
        std::hint::black_box(buffer);
        assert!(snapshot.current_commit_bytes > 0, "{snapshot:?}");
        assert!(
            snapshot.peak_commit_bytes >= snapshot.current_commit_bytes,
            "{snapshot:?}"
        );
        assert!(snapshot.current_rss_bytes > 0, "{snapshot:?}");
    }
}
