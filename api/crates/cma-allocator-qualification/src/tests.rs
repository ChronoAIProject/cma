use super::*;
use crate::status::parse_rss_kib;
use std::{
    alloc::{GlobalAlloc, System},
    cell::Cell,
};

static BLOCK_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn procfs_rss_requires_a_measurement_in_kib() {
    assert_eq!(
        parse_rss_kib("Name:\tworker\nVmRSS:\t 4096 kB\n").unwrap(),
        4096
    );
    for status in [
        "",
        "VmSize: 4096 kB\n",
        "VmRSS: unavailable kB\n",
        "VmRSS: -1 kB\n",
        "VmRSS: 4096 MB\n",
        "VmRSS: 184467440737095516160 kB\n",
    ] {
        assert!(parse_rss_kib(status).is_err(), "{status:?}");
    }
}

#[test]
fn every_measured_boundary_requires_zero_live_payloads() {
    assert!(check_live_blocks(0).is_ok());
    for count in [1, usize::MAX] {
        let error = check_live_blocks(count).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(
            error.to_string(),
            "allocator test retained live payload blocks"
        );
    }
}

#[test]
fn retention_accepts_the_limit_but_rejects_one_kib_more() {
    let baseline = 4096;
    assert!(check_retention(baseline, baseline - 1).is_ok());
    assert!(check_retention(baseline, 28672).is_ok());
    let error = check_retention(baseline, 28673).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(
        error.to_string(),
        "freed allocations retained 24577 KiB above warm baseline; limit 24576 KiB"
    );
}

#[test]
fn the_recorded_bad_allocator_cannot_pass_the_bound() {
    // Equal-work incident controls, expressed as growth above their warm RSS.
    assert!(check_retention(0, 4096).is_ok());
    assert!(check_retention(0, 35_892).is_err());
}

#[test]
fn completion_at_or_after_the_deadline_is_a_failure() {
    let deadline = Duration::from_secs(120);
    assert!(check_deadline(deadline - Duration::from_nanos(1)).is_ok());
    for elapsed in [deadline, deadline + Duration::from_nanos(1), Duration::MAX] {
        let error = check_deadline(elapsed).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(
            error.to_string(),
            "allocator qualification deadline exceeded"
        );
    }
}

#[test]
fn payload_ownership_covers_alignment_realloc_foreign_free_and_failed_handoff() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
    assert!(Block::new(31, 3, false).is_err());
    let Err(too_large) = Block::new(isize::MAX as usize, 1, false) else {
        panic!("the enlarged layout must fit the allocator limit");
    };
    assert_eq!(too_large.kind(), io::ErrorKind::Other);
    let Err(zero) = Block::new(0, 8, true) else {
        panic!("a zero-length layout must never reach the global allocator");
    };
    assert_eq!(zero.to_string(), "allocator test block has invalid size");
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
    let blocks = [false, true]
        .into_iter()
        .map(|grow| Block::new(31, 64, grow).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(LIVE.load(Ordering::Acquire), 2);
    for (block, size) in blocks.iter().zip([31, 38]) {
        assert_eq!(block.pointer % 64, 0);
        assert_eq!((block.layout.size(), block.layout.align()), (size, 64));
        // SAFETY: each block owns at least the 31 initialized bytes from new.
        let bytes = unsafe { std::slice::from_raw_parts(block.pointer as *const u8, 31) };
        assert_eq!(bytes, &[17; 31]);
    }
    thread::spawn(move || drop(blocks)).join().unwrap();
    assert_eq!(LIVE.load(Ordering::Acquire), 0);

    let (sender, receiver) = mpsc::sync_channel(1);
    drop(receiver);
    let refused = sender.send(vec![Block::new(127, 8, true).unwrap()]);
    assert!(refused.is_err());
    drop(refused);
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

#[test]
fn immediate_foreign_frees_cannot_reduce_the_warmup_working_set() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    for round in [0, WARMUP - 1, WARMUP, ROUNDS - 1] {
        let mut batches = 0;
        handoff_round(round, |worker, blocks| {
            assert_eq!(worker, batches);
            assert_eq!(blocks.len(), BLOCKS);
            assert_eq!(LIVE.load(Ordering::Acquire), (WORKERS - worker) * BLOCKS);
            thread::spawn(move || drop(blocks)).join().unwrap();
            batches += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(batches, WORKERS);
        assert_eq!(LIVE.load(Ordering::Acquire), 0);
    }
}

#[test]
fn failed_round_handoff_releases_sent_and_unsent_batches() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let mut batches = 0;
    let result = handoff_round(WARMUP, |worker, blocks| {
        if worker == 1 {
            return Err(io::Error::other("synthetic handoff refusal"));
        }
        thread::spawn(move || drop(blocks)).join().unwrap();
        batches += 1;
        Ok(())
    });
    assert_eq!(batches, 1);
    assert_eq!(result.unwrap_err().to_string(), "synthetic handoff refusal");
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

#[test]
fn rss_uses_the_first_field_and_checks_word_overflow() {
    for (status, expected) in [
        ("VmRSS: 0 kB", 0),
        ("VmRSS:\u{2003}+0049\u{a0}kB\t\r\n", 49),
        (" VmRSS: 3 kB\nVmRSS:51kB\nVmRSS: 99 kB", 51),
    ] {
        assert_eq!(parse_rss_kib(status).unwrap(), expected);
    }
    assert_eq!(
        parse_rss_kib(&format!("VmRSS: {} kB", usize::MAX)).unwrap(),
        usize::MAX
    );
    for status in [
        "VmRSS: invalid kB\nVmRSS: 22 kB",
        "VmRSS: 6 MB\nVmRSS: 22 kB",
        "VmRSS: + kB",
        "VmRSS: -0 kB",
        "VmRSS: 1 0 kB",
    ] {
        let error = parse_rss_kib(status).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), "VmRSS in KiB is unavailable");
    }
}

#[test]
fn handoff_keeps_the_exact_cycle_and_releases_on_partial_delivery() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let mut sent = 0;
    let result = handoff_round(0, |worker, blocks| {
        assert_eq!(worker, sent);
        assert_eq!(blocks.len(), 128);
        assert_eq!(LIVE.load(Ordering::Acquire), (4 - worker) * 128);
        let expected = [
            (38, 64),
            (63, 8),
            (127, 8),
            (262, 8),
            (511, 8),
            (1023, 8),
            (2054, 8),
            (4095, 64),
            (8191, 8),
            (16358, 8),
            (32735, 8),
            (31, 8),
        ];
        if worker == 0 {
            for (block, pair) in blocks.iter().zip(expected) {
                assert_eq!((block.layout.size(), block.layout.align()), pair);
            }
            assert_eq!(blocks[21].layout.size(), 32742);
            assert_eq!(blocks[21].layout.align(), 64);
        } else {
            assert_eq!(blocks[0].layout.size(), 70);
            return Err(io::Error::other("second batch refused"));
        }
        thread::spawn(move || drop(blocks)).join().unwrap();
        sent += 1;
        Ok(())
    });
    assert_eq!(sent, 1);
    assert_eq!(result.unwrap_err().to_string(), "second batch refused");
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

#[test]
fn unwinding_handoff_releases_current_and_pending_batches() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let mut delivered = 0;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        handoff_round(4095, |worker, blocks| {
            if worker == 2 {
                std::panic::panic_any(42u32);
            }
            thread::spawn(move || drop(blocks)).join().unwrap();
            delivered += 1;
            Ok(())
        })
    }));
    let panic = outcome.expect_err("the third callback must unwind");
    assert_eq!(panic.downcast_ref::<u32>(), Some(&42));
    assert_eq!(delivered, 2);
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
    drop(Block::new(31, 64, true).unwrap());
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

// Observe the actual release even when run stops before startup on a host
// without procfs. Only the unit-test binary installs this allocator.
struct ReleaseObserver;

#[global_allocator]
static ALLOCATOR: ReleaseObserver = ReleaseObserver;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Allocation,
    Resize,
}

thread_local! {
    static REFUSAL: Cell<Option<(Refusal, usize)>> = const { Cell::new(None) };
}

fn should_refuse(layout: Layout, refusal: Refusal) -> bool {
    layout.size() == 31
        && layout.align() == 64
        && REFUSAL
            .try_with(|armed| {
                if armed.get() == Some((refusal, LIVE.load(Ordering::Relaxed))) {
                    armed.set(None);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false)
}

static WATCH: AtomicUsize = AtomicUsize::new(0);
static RELEASE_SIZE: AtomicUsize = AtomicUsize::new(0);
static RELEASE_ALIGNMENT: AtomicUsize = AtomicUsize::new(0);
static LIVE_AT_FREE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: All successful requests go directly to System. The hook never accesses
// payload bytes, allocates, locks, formats, or unwinds. Claim the watched
// address before System can make it available to another allocation.
unsafe impl GlobalAlloc for ReleaseObserver {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if should_refuse(layout, Refusal::Allocation) {
            return std::ptr::null_mut();
        }
        // The payload assertion reads the first 31 bytes even when a
        // control omits the production write. Start those blocks initialized.
        if layout.size() == 31 && layout.align() == 64 {
            // SAFETY: The caller supplied this valid nonempty layout.
            return unsafe { System.alloc_zeroed(layout) };
        }
        // SAFETY: The caller supplied this valid nonempty layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if WATCH
            .compare_exchange(pointer as usize, 0, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            RELEASE_SIZE.store(layout.size(), Ordering::Relaxed);
            RELEASE_ALIGNMENT.store(layout.align(), Ordering::Relaxed);
            LIVE_AT_FREE.store(LIVE.load(Ordering::Acquire), Ordering::Relaxed);
        }
        // SAFETY: Forward the caller's live pointer and exact current layout.
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if size == 38 && should_refuse(layout, Refusal::Resize) {
            // Null leaves ownership with the original block.
            WATCH.store(pointer as usize, Ordering::Relaxed);
            return std::ptr::null_mut();
        }
        // SAFETY: Forward the live allocation and supplied new size unchanged.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

fn watch_release(block: &Block) {
    RELEASE_SIZE.store(0, Ordering::Relaxed);
    RELEASE_ALIGNMENT.store(0, Ordering::Relaxed);
    LIVE_AT_FREE.store(0, Ordering::Relaxed);
    WATCH.store(block.pointer, Ordering::Relaxed);
}

fn assert_release(size: usize, live_at_free: usize) {
    assert_eq!(WATCH.load(Ordering::Relaxed), 0);
    assert_eq!(RELEASE_SIZE.load(Ordering::Relaxed), size);
    assert_eq!(RELEASE_ALIGNMENT.load(Ordering::Relaxed), 64);
    assert_eq!(LIVE_AT_FREE.load(Ordering::Relaxed), live_at_free);
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

#[test]
fn release_precedes_publication_for_both_layouts() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    for (grow, expected) in [(false, 31), (true, 38)] {
        let block = Block::new(31, 64, grow).unwrap();
        watch_release(&block);
        thread::spawn(move || drop(block)).join().unwrap();
        // Thread join publishes the observations together.
        assert_release(expected, 1);
    }
}

#[test]
fn unwind_releases_the_resized_block_before_publishing_zero() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let block = Block::new(31, 64, true).unwrap();
    watch_release(&block);
    let outcome = std::panic::catch_unwind(move || {
        let _owned = block;
        std::panic::panic_any(73u32);
    });
    let panic = outcome.expect_err("the owner must unwind");
    assert_eq!(panic.downcast_ref::<u32>(), Some(&73));
    assert_release(38, 1);
}

#[test]
fn resize_refusal_releases_the_original_layout() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    RELEASE_SIZE.store(0, Ordering::Relaxed);
    LIVE_AT_FREE.store(0, Ordering::Relaxed);
    REFUSAL.set(Some((Refusal::Resize, 1)));
    let result = Block::new(31, 64, true);
    assert!(REFUSAL.take().is_none());
    let Err(error) = result else {
        panic!("the injected refusal must reach the caller");
    };
    assert_eq!(error.to_string(), "allocator refused bounded test resize");
    assert_release(31, 1);
}

#[test]
fn allocation_or_resize_refusal_releases_a_partially_built_round() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    // Round zero, worker 1, item 21 uses 31 bytes at alignment 64 and grows
    // to 38. The first batch and the first 21 blocks of the next batch are
    // still local. Only the resize attempt owns the current block too.
    for (refusal, live_at_refusal, message) in [
        (
            Refusal::Allocation,
            149,
            "allocator refused bounded test block",
        ),
        (
            Refusal::Resize,
            150,
            "allocator refused bounded test resize",
        ),
    ] {
        assert_eq!(LIVE.load(Ordering::Acquire), 0);
        assert!(REFUSAL.replace(Some((refusal, live_at_refusal))).is_none());
        let result = handoff_round(0, |_, _| panic!("an incomplete round must not be sent"));
        assert!(REFUSAL.take().is_none(), "the fault must be injected");
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), message);
        if refusal == Refusal::Resize {
            assert_release(31, 150);
        }
        assert_eq!(LIVE.load(Ordering::Acquire), 0);
    }
}

#[test]
fn exercise_refuses_a_disconnected_worker_after_partial_delivery() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let (sender, receiver) = mpsc::sync_channel::<Vec<Block>>(1);
    let worker = thread::spawn(move || {
        let blocks = receiver.recv().unwrap();
        assert_eq!(blocks.len(), 128);
        drop(blocks);
    });
    let (disconnected, receiver) = mpsc::sync_channel(1);
    drop(receiver);
    let (third, third_receiver) = mpsc::sync_channel(1);
    let (fourth, fourth_receiver) = mpsc::sync_channel(1);
    let senders = [sender, disconnected, third, fourth];
    let (acknowledge, done) = mpsc::sync_channel(4);
    drop(acknowledge);

    let result = exercise(&senders, &done, Instant::now());
    assert!(matches!(
        third_receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    assert!(matches!(
        fourth_receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    drop(senders);
    worker.join().unwrap();

    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "allocator worker exited before handoff");
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

#[test]
fn exercise_refuses_missing_acknowledgements_after_delivery() {
    let _guard = BLOCK_TEST_LOCK.lock().unwrap();
    let mut senders = Vec::new();
    let mut workers = Vec::new();
    for _ in 0..4 {
        let (sender, receiver) = mpsc::sync_channel::<Vec<Block>>(1);
        senders.push(sender);
        workers.push(thread::spawn(move || {
            let blocks = receiver.recv().unwrap();
            assert_eq!(blocks.len(), 128);
            drop(blocks);
        }));
    }
    let (acknowledge, done) = mpsc::sync_channel(4);
    // Disconnect immediately instead of waiting for the real 10-second timeout.
    drop(acknowledge);

    let result = exercise(&senders, &done, Instant::now());
    drop(senders);
    for worker in workers {
        worker.join().unwrap();
    }

    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "allocator worker did not finish");
    assert_eq!(LIVE.load(Ordering::Acquire), 0);
}

fn assert_refusal(error: io::Error, message: &str) {
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.raw_os_error(), None);
    assert_eq!(error.to_string(), message);
}

#[test]
fn status_rules_require_exact_prefix_unit_and_unsigned_value() {
    for (status, expected) in [
        ("VmRSS: 0 kB\n", 0),
        ("Name:\tworker\r\nVmRSS:\u{2003}+0049\u{a0}kB\t\r\n", 49),
        ("VmRSS:51kB\nVmRSS: 99 MB\n", 51),
        (" VmRSS: 1 kB\nVmRSSs: 2 kB\nvmrss: 3 kB\nVmRSS: 4 kB", 4),
    ] {
        assert_eq!(
            status::parse_rss_kib(status).unwrap(),
            expected,
            "{status:?}"
        );
    }
    assert_eq!(
        status::parse_rss_kib(&format!("VmRSS: {} kB", usize::MAX)).unwrap(),
        usize::MAX
    );
    assert_refusal(
        status::parse_rss_kib(&format!("VmRSS: {}0 kB", usize::MAX)).unwrap_err(),
        "VmRSS in KiB is unavailable",
    );
    let first_overflow = usize::MAX as u128 + 1;
    assert_refusal(
        status::parse_rss_kib(&format!("VmRSS: {first_overflow} kB")).unwrap_err(),
        "VmRSS in KiB is unavailable",
    );
    for status in [
        "",
        "VmSize: 3 kB",
        "VmRS",
        "VmRSS: 5 KB",
        "VmRSS: 5 kB extra",
        "VmRSS: kB",
        "VmRSS: + kB",
        "VmRSS: -0 kB",
        "VmRSS: １ kB",
        "VmRSS: 1_0 kB",
        "VmRSS: 1 0 kB",
        "VmRSS: + 10 kB",
        "VmRSS: invalid kB\nVmRSS: 22 kB",
        "VmRSS: 6 MB\nVmRSS: 22 kB",
    ] {
        assert_refusal(
            status::parse_rss_kib(status).unwrap_err(),
            "VmRSS in KiB is unavailable",
        );
    }
    assert_eq!(
        status::parse_affinity("Cpus_allowed_list: \t2-3,8\r\nCpus_allowed_list: 99\n").unwrap(),
        "2-3,8"
    );
    assert_eq!(
        status::parse_affinity("Cpus_allowed_list: \nCpus_allowed_list: 2-3").unwrap(),
        ""
    );
    assert_refusal(
        status::parse_affinity("Cpus_allowed:\t3\n Cpus_allowed_list: 2").unwrap_err(),
        "CPU affinity is unavailable",
    );
}

#[test]
fn bounds_include_the_last_valid_readings_and_refuse_the_next() {
    assert!(rules::no_live_blocks(0));
    assert!(!rules::no_live_blocks(1));
    assert!(!rules::no_live_blocks(usize::MAX));
    assert!(rules::before_deadline(119));
    assert!(!rules::before_deadline(120));
    assert!(!rules::before_deadline(121));
    assert!(!rules::before_deadline(u64::MAX));
    assert_eq!(rules::retained_growth(4096, 4095), 0);
    assert_eq!(rules::retained_growth(4096, 4096), 0);
    assert_eq!(rules::retained_growth(4096, 4097), 1);
    assert_eq!(rules::retained_growth(4096, 28672), 24576);
    assert_eq!(rules::retained_growth(0, usize::MAX), usize::MAX);
    assert!(rules::within_retention_limit(24575));
    assert!(rules::within_retention_limit(24576));
    assert!(!rules::within_retention_limit(24577));
    assert!(!rules::within_retention_limit(usize::MAX));
    assert_eq!(rules::peak_retention(103, 36), 103);
    assert_eq!(rules::peak_retention(103, 103), 103);
    assert_eq!(rules::peak_retention(36, 103), 103);
}

#[test]
fn workload_cycles_sizes_and_only_grows_selected_aligned_blocks() {
    use rules::AllocationStep::{Keep, Refuse, Resize};

    assert_eq!(
        (rules::ROUNDS, rules::WORKERS, rules::BLOCKS),
        (4096, 4, 128)
    );
    for (item, expected) in [
        (0, (31, 64, true)),
        (1, (63, 8, false)),
        (2, (127, 8, false)),
        (3, (255, 8, true)),
        (4, (511, 8, false)),
        (5, (1023, 8, false)),
        (6, (2047, 8, true)),
        (7, (4095, 64, false)),
        (8, (8191, 8, false)),
        (9, (16351, 8, true)),
        (10, (32735, 8, false)),
        (11, (31, 8, false)),
        (21, (32735, 64, true)),
    ] {
        assert_eq!(rules::block_dimensions(0, 0, item), expected, "{item}");
    }
    assert_eq!(rules::block_dimensions(1, 0, 0), (63, 64, true));
    assert_eq!(rules::block_dimensions(0, 1, 0), (63, 64, true));
    assert_eq!(rules::block_dimensions(4095, 3, 127), (63, 8, false));
    assert_eq!(rules::grown_size(0), Some(7));
    assert_eq!(rules::grown_size(1), Some(8));
    assert_eq!(rules::grown_size(31), Some(38));
    assert_eq!(rules::grown_size(usize::MAX - 7), Some(usize::MAX));
    assert_eq!(rules::grown_size(usize::MAX - 6), None);
    assert!(matches!(
        rules::allocation_step(None::<usize>, false),
        Refuse
    ));
    assert!(matches!(
        rules::allocation_step(None::<usize>, true),
        Refuse
    ));
    assert!(matches!(rules::allocation_step(Some(71), false), Keep(71)));
    assert!(matches!(rules::allocation_step(Some(73), true), Resize(73)));
}

#[test]
fn lifecycle_keeps_exact_checkpoints_and_failure_precedence() {
    use rules::Checkpoint;
    use rules::CompletionError::{Reported, WorkerPanicked};

    let mut warmup = Vec::new();
    let mut samples = Vec::new();
    assert_eq!(rules::WARMUP, 256);
    for completed in 1..=4096 {
        match rules::checkpoint(completed) {
            Checkpoint::None => {}
            Checkpoint::Baseline => warmup.push(completed),
            Checkpoint::Retention => samples.push(completed),
        }
    }
    assert_eq!(warmup, [256]);
    assert_eq!(samples, [512, 1024, 1536, 2048, 2560, 3072, 3584, 4096]);
    for worker_failed in [false, true] {
        for sampled in [Err("final sample failed"), Ok(43)] {
            assert!(matches!(
                rules::complete_workers(Err("exercise failed"), worker_failed, sampled),
                Err(Reported("exercise failed"))
            ));
            let finished = rules::complete_workers(Ok(37), worker_failed, sampled);
            if worker_failed {
                assert!(matches!(finished, Err(WorkerPanicked)));
            } else {
                match sampled {
                    Err(_) => assert!(matches!(finished, Err(Reported("final sample failed")))),
                    Ok(_) => assert!(matches!(finished, Ok((37, 43)))),
                }
            }
        }
    }
}

#[test]
fn procfs_fields_find_the_first_line_and_trim_utf8_whitespace() {
    let status = "XVmRSS: 90 kB\r\nVmRSS:\u{85}\u{1680}+42\u{202f}kB\u{3000}\r\nVmRSS: 90 kB";
    assert_eq!(status::parse_rss_kib(status).unwrap(), 42);
    let status = "VmRSS:\u{2007}\r\nVmRSS: 42 kB";
    assert_eq!(
        status::parse_rss_kib(status).unwrap_err().to_string(),
        "VmRSS in KiB is unavailable"
    );

    let sample = "Cpus_allowed_list:\u{a0}\u{2000}0-7\u{205f}\u{2028}\r\nCpus_allowed_list: 9";
    assert_eq!(status::parse_affinity(sample).unwrap(), "0-7");
    let sample = "Cpus_allowed_list:\u{200b}0-7\u{feff}";
    assert_eq!(
        status::parse_affinity(sample).unwrap(),
        "\u{200b}0-7\u{feff}"
    );
}
