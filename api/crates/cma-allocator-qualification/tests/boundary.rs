//! Exercise the public qualification entry point with an instrumented allocator.

use cma_allocator_qualification::run;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs, io,
    ptr::{self, null_mut},
    sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::Relaxed},
};

#[derive(Clone, Copy)]
enum Probe {
    Observe,
    RefuseAllocation,
    RefuseResize,
}

thread_local! {
    // Const cells have no destructor and need no heap allocation in the hooks.
    static CALLER_PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
    static RESIZE_ATTEMPTED: Cell<bool> = const { Cell::new(false) };
    static WATCH_FIRST_BLOCK: Cell<bool> = const { Cell::new(false) };
}

static WATCHED_BLOCK: AtomicPtr<u8> = AtomicPtr::new(null_mut());
static FREED_SIZE: AtomicUsize = AtomicUsize::new(0);
static FREED_ALIGN: AtomicUsize = AtomicUsize::new(0);
static FREED_ON_CALLER: AtomicBool = AtomicBool::new(false);
static RESIZE_SAW_COMMITTED_BYTES: AtomicBool = AtomicBool::new(false);

struct TestAllocator;

#[global_allocator]
static ALLOCATOR: TestAllocator = TestAllocator;

// SAFETY: All real allocations use System with the caller's original arguments.
// The injected failures return null, leaving the old allocation live on a
// failed realloc. The watched allocation is initialized before returning it.
unsafe impl GlobalAlloc for TestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // The first payload is 31 bytes at alignment 64. Arm only the calling
        // thread and intercept this layout once per invocation.
        let probe = if layout.size() == 31
            && layout.align() == 64
            && WATCH_FIRST_BLOCK
                .try_with(|watch| watch.replace(false))
                .unwrap_or(false)
        {
            CALLER_PROBE.try_with(Cell::get).unwrap_or(None)
        } else {
            None
        };
        if matches!(probe, Some(Probe::RefuseAllocation)) {
            return null_mut();
        }
        // SAFETY: GlobalAlloc's caller supplies a valid nonzero layout.
        let block = unsafe { System.alloc(layout) };
        if probe.is_some() && !block.is_null() {
            // SAFETY: System just allocated the watched nonzero layout. Give
            // the test a known input even if a candidate omits payload writes.
            unsafe { block.write_bytes(0, layout.size()) };
            WATCHED_BLOCK.store(block, Relaxed);
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Forward the caller's valid nonzero layout unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if layout.size() == 31
            && layout.align() == 64
            && new_size == 38
            && matches!(
                CALLER_PROBE.try_with(Cell::get),
                Ok(Some(Probe::RefuseAllocation))
            )
        {
            let _ = RESIZE_ATTEMPTED.try_with(|attempted| attempted.set(true));
        }
        let watched = ptr::eq(WATCHED_BLOCK.load(Relaxed), block);
        if watched {
            // SAFETY: The caller owns the watched, initialized allocation and
            // its original layout. Observe it before System can move it.
            let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
            RESIZE_SAW_COMMITTED_BYTES.store(bytes == [17; 31], Relaxed);
            if matches!(
                CALLER_PROBE.try_with(Cell::get),
                Ok(Some(Probe::RefuseResize))
            ) {
                return null_mut();
            }
            // A moved allocation leaves its old address available for reuse.
            WATCHED_BLOCK.store(null_mut(), Relaxed);
        }
        // SAFETY: Forward the live allocation and its layout and size unchanged.
        let resized = unsafe { System.realloc(block, layout, new_size) };
        if watched {
            let live_block = if resized.is_null() { block } else { resized };
            WATCHED_BLOCK.store(live_block, Relaxed);
        }
        resized
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if ptr::eq(WATCHED_BLOCK.load(Relaxed), block)
            && WATCHED_BLOCK
                .compare_exchange(block, null_mut(), Relaxed, Relaxed)
                .is_ok()
        {
            let on_caller = matches!(CALLER_PROBE.try_with(Cell::get), Ok(Some(_)));
            FREED_SIZE.store(layout.size(), Relaxed);
            FREED_ALIGN.store(layout.align(), Relaxed);
            FREED_ON_CALLER.store(on_caller, Relaxed);
        }
        // SAFETY: Forward the owned allocation and its current layout unchanged.
        unsafe { System.dealloc(block, layout) };
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Free {
    size: usize,
    alignment: usize,
    on_caller: bool,
}

fn qualify_with_probe(probe: Probe) -> (io::Result<()>, Option<Free>, bool) {
    FREED_SIZE.store(0, Relaxed);
    RESIZE_SAW_COMMITTED_BYTES.store(false, Relaxed);
    RESIZE_ATTEMPTED.set(false);
    CALLER_PROBE.set(Some(probe));
    WATCH_FIRST_BLOCK.set(true);
    let result = run();
    CALLER_PROBE.set(None);
    assert!(
        !WATCH_FIRST_BLOCK.replace(false),
        "first payload was never attempted: {result:?}"
    );
    // Handoff publishes the tracked pointer. Joining publishes the worker's
    // free observation to this thread.
    assert!(
        WATCHED_BLOCK.load(Relaxed).is_null(),
        "first payload leaked"
    );
    let size = FREED_SIZE.load(Relaxed);
    let free = (size != 0).then(|| Free {
        size,
        alignment: FREED_ALIGN.load(Relaxed),
        on_caller: FREED_ON_CALLER.load(Relaxed),
    });
    (result, free, RESIZE_SAW_COMMITTED_BYTES.load(Relaxed))
}

fn assert_refusal(error: io::Error, message: &str) {
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.raw_os_error(), None);
    assert_eq!(error.to_string(), message);
}

#[test]
fn public_run_checks_foreign_frees_and_propagates_failures() {
    let status = match fs::read_to_string("/proc/self/status") {
        Ok(status) => status,
        Err(expected) => {
            let error = run().expect_err("qualification requires readable procfs");
            assert_eq!(error.kind(), expected.kind());
            assert_eq!(error.raw_os_error(), expected.raw_os_error());
            assert_eq!(error.to_string(), expected.to_string());
            return;
        }
    };
    if !status.lines().any(|line| line.starts_with("VmRSS:")) {
        let error = run().expect_err("qualification requires an RSS measurement");
        assert_refusal(error, "VmRSS in KiB is unavailable");
        return;
    }
    if !status
        .lines()
        .any(|line| line.starts_with("Cpus_allowed_list:"))
    {
        let error = run().expect_err("qualification requires an affinity report");
        assert_refusal(error, "CPU affinity is unavailable");
        return;
    }
    drop(status);

    // One full qualification exercises the foreign free. Each refusal stops
    // in the first block of the first round.
    let (result, free, committed) = qualify_with_probe(Probe::Observe);
    result.expect("qualification with the system allocator");
    assert!(
        committed,
        "the allocator must see the original byte pattern"
    );
    assert_eq!(
        free,
        Some(Free {
            size: 38,
            alignment: 64,
            on_caller: false,
        })
    );

    let (result, free, committed) = qualify_with_probe(Probe::RefuseAllocation);
    assert_refusal(
        result.expect_err("the failed allocation must refuse qualification"),
        "allocator refused bounded test block",
    );
    assert_eq!(free, None);
    assert!(!committed, "a refused allocation has no committed bytes");
    assert!(
        !RESIZE_ATTEMPTED.get(),
        "allocation refusal must not attempt resize"
    );

    let (result, free, committed) = qualify_with_probe(Probe::RefuseResize);
    assert_refusal(
        result.expect_err("the failed resize must refuse qualification"),
        "allocator refused bounded test resize",
    );
    assert!(committed, "resize must see the initialized original block");
    assert_eq!(
        free,
        Some(Free {
            size: 31,
            alignment: 64,
            on_caller: true,
        })
    );
}
