//! In-process `/proc/self/status` and `mimalloc` memory sampling.
//!
//! Allocator sampling reads directly from the linked `mimalloc` global
//! allocator without allocating, and `/proc/self/status` parsing degrades
//! field-by-field to `None` when absent or malformed.

#[cfg(any(target_os = "linux", test))]
const KIB_BYTES: u64 = 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ProcStatusMemory {
    pub(super) rss_bytes: Option<u64>,
    pub(super) rss_anon_bytes: Option<u64>,
    pub(super) rss_file_bytes: Option<u64>,
    pub(super) vsize_bytes: Option<u64>,
    pub(super) threads: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct AllocatorMemorySnapshot {
    pub(super) current_rss_bytes: u64,
    pub(super) current_commit_bytes: u64,
    pub(super) peak_commit_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ProcessMemorySnapshot {
    pub(super) proc_status: ProcStatusMemory,
    pub(super) allocator: AllocatorMemorySnapshot,
}

pub(super) trait ProcessMemoryProbe {
    fn snapshot(&self) -> ProcessMemorySnapshot;
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LiveProcessMemoryProbe;

impl ProcessMemoryProbe for LiveProcessMemoryProbe {
    fn snapshot(&self) -> ProcessMemorySnapshot {
        ProcessMemorySnapshot {
            proc_status: read_proc_status(),
            allocator: sample_allocator_memory(),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_proc_status(text: &str) -> ProcStatusMemory {
    let mut memory = ProcStatusMemory::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "VmRSS" => memory.rss_bytes = parse_kib_bytes(value),
            "RssAnon" => memory.rss_anon_bytes = parse_kib_bytes(value),
            "RssFile" => memory.rss_file_bytes = parse_kib_bytes(value),
            "VmSize" => memory.vsize_bytes = parse_kib_bytes(value),
            "Threads" => memory.threads = parse_u64_count(value),
            _ => {}
        }
    }
    memory
}

#[cfg(any(target_os = "linux", test))]
fn parse_kib_bytes(raw: &str) -> Option<u64> {
    let mut parts = raw.split_ascii_whitespace();
    let digits = parts.next()?;
    let unit = parts.next()?;
    if unit != "kB" || parts.next().is_some() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(KIB_BYTES)
}

#[cfg(any(target_os = "linux", test))]
fn parse_u64_count(raw: &str) -> Option<u64> {
    let mut parts = raw.split_ascii_whitespace();
    let digits = parts.next()?;
    if parts.next().is_some() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn read_proc_status() -> ProcStatusMemory {
    std::fs::read_to_string("/proc/self/status")
        .map(|text| parse_proc_status(&text))
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
fn read_proc_status() -> ProcStatusMemory {
    ProcStatusMemory::default()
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
pub(super) fn sample_allocator_memory() -> AllocatorMemorySnapshot {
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
    let peak_commit_bytes = (peak_commit as u64).max(current_commit_bytes);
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
