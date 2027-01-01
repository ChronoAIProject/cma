//! Qualify the linked allocator, including frees on persistent foreign threads.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod rules;
mod status;
mod status_range;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

use std::{
    alloc::{alloc, dealloc, realloc, Layout},
    io,
    num::NonZeroUsize,
    ptr::NonNull,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use rules::{
    allocation_step, before_deadline, block_dimensions, checkpoint, complete_workers, grown_size,
    no_live_blocks, peak_retention, retained_growth, retention_refusal, AllocationStep, Checkpoint,
    CompletionError, BLOCKS, RETAINED_LIMIT_KIB, ROUNDS, WARMUP, WORKERS,
};
use status::{parse_affinity, rss_kib};

static LIVE: AtomicUsize = AtomicUsize::new(0);

struct Block {
    pointer: usize,
    layout: Layout,
}

impl Block {
    // formal: core — Apply the allocation and resize decisions while preserving ownership and converting allocator refusals to I/O errors. | rules::allocation_step
    fn new(size: usize, alignment: usize, grow: bool) -> io::Result<Self> {
        let layout = Layout::from_size_align(size, alignment).map_err(io::Error::other)?;
        let size = NonZeroUsize::new(size)
            .ok_or_else(|| io::Error::other("allocator test block has invalid size"))?;
        let grown_size = grown_size(size.get())
            .and_then(NonZeroUsize::new)
            .ok_or_else(|| io::Error::other("allocator test block has invalid size"))?;
        let grown_layout =
            Layout::from_size_align(grown_size.get(), alignment).map_err(io::Error::other)?;
        // SAFETY: Size is nonzero. Retain the validated layout until Drop.
        let pointer = unsafe { alloc(layout) };
        let (pointer, resize) = match allocation_step(NonNull::new(pointer), grow) {
            AllocationStep::Refuse => {
                return Err(io::Error::other("allocator refused bounded test block"));
            }
            AllocationStep::Keep(pointer) => (pointer.as_ptr(), false),
            AllocationStep::Resize(pointer) => (pointer.as_ptr(), true),
        };
        let mut block = Self {
            pointer: pointer as usize,
            layout,
        };
        LIVE.fetch_add(1, Ordering::Relaxed);
        // Commit every byte: virtual address reservations cannot pass an RSS test.
        // SAFETY: this pointer owns layout.size() valid writable bytes.
        unsafe { pointer.write_bytes(17, size.get()) };
        if resize {
            // SAFETY: pointer/layout still identify this live allocation; the
            // new nonzero size preserves alignment. Failure keeps the old block.
            let moved = unsafe { realloc(pointer, layout, grown_size.get()) };
            if moved.is_null() {
                return Err(io::Error::other("allocator refused bounded test resize"));
            }
            block.pointer = moved as usize;
            block.layout = grown_layout;
        }
        Ok(block)
    }
}

impl Drop for Block {
    // formal: blocked — Free the owned pointer before decrementing the live count. | std::alloc::dealloc and AtomicUsize::fetch_sub | The allocator consumes the live pointer and layout before the atomic count publication. Both calls are library effects. | public_run_checks_foreign_frees_and_propagates_failures
    fn drop(&mut self) {
        // SAFETY: Block has sole ownership, is never cloned, and records the
        // current layout after realloc. Moving it across threads transfers ownership.
        unsafe { dealloc(self.pointer as *mut u8, self.layout) };
        LIVE.fetch_sub(1, Ordering::Release);
    }
}

// formal: core — Turn a nonzero live payload count into the corresponding qualification refusal. | rules::no_live_blocks
fn check_live_blocks(live: usize) -> io::Result<()> {
    if !no_live_blocks(live) {
        return Err(io::Error::other(
            "allocator test retained live payload blocks",
        ));
    }
    Ok(())
}

// formal: core — Check the deadline from whole seconds and preserve the deadline refusal. | rules::before_deadline
fn check_deadline(elapsed: Duration) -> io::Result<()> {
    // The deadline has no fractional second, so this preserves the comparison
    // for every Duration, including the last nanosecond before the deadline.
    if !before_deadline(elapsed.as_secs()) {
        return Err(io::Error::other(
            "allocator qualification deadline exceeded",
        ));
    }
    Ok(())
}

// formal: core — Report the measured growth and the exact cap on a retention refusal. | rules::retention_refusal
fn check_retention(baseline: usize, rss: usize) -> io::Result<()> {
    if let Some(retained) = retention_refusal(baseline, rss) {
        return Err(io::Error::other(format!(
            "freed allocations retained {retained} KiB above warm baseline; limit {RETAINED_LIMIT_KIB} KiB"
        )));
    }
    Ok(())
}

// formal: core — Check the observed live count before reading and reporting RSS. | rules::no_live_blocks
fn sample(boundary: &str, started: Instant) -> io::Result<usize> {
    let live = LIVE.load(Ordering::Acquire);
    check_live_blocks(live)?;
    let rss = rss_kib()?;
    println!(
        "allocator-self-test boundary={boundary} live_blocks={live} rss_kib={rss} elapsed_ms={}",
        started.elapsed().as_millis()
    );
    Ok(rss)
}

// formal: core — Allocate each selected block before sending any batch, keeping unsent ownership local on failure. | rules::block_dimensions
fn handoff_round(
    round: usize,
    mut send: impl FnMut(usize, Vec<Block>) -> io::Result<()>,
) -> io::Result<()> {
    // Warm the same peak live working set regardless of how quickly workers free.
    // Handing off during allocation lets scheduling inflate RSS only after warmup.
    let mut batches = Vec::with_capacity(WORKERS);
    for worker in 0..WORKERS {
        let mut blocks = Vec::with_capacity(BLOCKS);
        for item in 0..BLOCKS {
            let (size, alignment, grow) = block_dimensions(round, worker, item);
            blocks.push(Block::new(size, alignment, grow)?);
        }
        batches.push(blocks);
    }
    for (worker, blocks) in batches.into_iter().enumerate() {
        send(worker, blocks)?;
    }
    Ok(())
}

// formal: core — Apply the checkpoint choice after the round's drop acknowledgements. | rules::checkpoint
fn exercise(
    senders: &[mpsc::SyncSender<Vec<Block>>],
    done: &mpsc::Receiver<()>,
    started: Instant,
) -> io::Result<usize> {
    let mut baseline = 0;
    let mut retained = 0;
    for round in 0..ROUNDS {
        check_deadline(started.elapsed())?;
        handoff_round(round, |worker, blocks| {
            senders[worker]
                .send(blocks)
                .map_err(|_| io::Error::other("allocator worker exited before handoff"))
        })?;
        // An acknowledgement follows Drop of the complete batch, including its
        // vector. No payload allocation remains live at any measured boundary.
        for _ in 0..WORKERS {
            done.recv_timeout(Duration::from_secs(10))
                .map_err(|_| io::Error::other("allocator worker did not finish"))?;
        }
        let completed = round + 1;
        match checkpoint(completed) {
            Checkpoint::None => {}
            Checkpoint::Baseline => baseline = sample(&completed.to_string(), started)?,
            Checkpoint::Retention => {
                let rss = sample(&completed.to_string(), started)?;
                retained = peak_retention(retained, retained_growth(baseline, rss));
            }
        }
    }
    check_retention(0, retained)?;
    Ok(baseline)
}

// formal: core — Join all started workers and pass the observed results through the completion rule before checking final retention and time. | rules::complete_workers
pub fn run() -> io::Result<()> {
    let started = Instant::now();
    rss_kib()?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let affinity = parse_affinity(&status)?;
    println!("allocator-self-test cpu_affinity={affinity}");
    println!(
        "allocator-self-test workers={WORKERS} blocks_per_worker={BLOCKS} rounds={ROUNDS} warmup={WARMUP} retained_limit_kib={RETAINED_LIMIT_KIB}"
    );
    let (acknowledge, done) = mpsc::sync_channel(WORKERS);
    let mut senders = Vec::new();
    let mut workers = Vec::new();
    let result = (|| {
        for _ in 0..WORKERS {
            let (sender, receiver) = mpsc::sync_channel::<Vec<Block>>(1);
            let acknowledge = acknowledge.clone();
            workers.push(thread::Builder::new().spawn(move || {
                while let Ok(blocks) = receiver.recv() {
                    drop(blocks);
                    if acknowledge.send(()).is_err() {
                        break;
                    }
                }
            })?);
            senders.push(sender);
        }
        exercise(&senders, &done, started)
    })();
    // Close both directions before joining, including partial startup/error
    // paths, so a blocked acknowledgement cannot strand a persistent worker.
    drop(senders);
    drop(done);
    let mut worker_failed = false;
    for worker in workers {
        worker_failed |= worker.join().is_err();
    }
    let final_sample = sample("quiesced", started);
    let (baseline, final_rss) =
        complete_workers(result, worker_failed, final_sample).map_err(|error| match error {
            CompletionError::Reported(error) => error,
            CompletionError::WorkerPanicked => {
                io::Error::other("allocator qualification worker panicked")
            }
        })?;
    // Worker teardown belongs to qualification too. Neither late completion nor
    // retention seen only after the final round may turn into a successful gate.
    check_retention(baseline, final_rss)?;
    check_deadline(started.elapsed())?;
    println!("allocator-self-test outcome=ok");
    Ok(())
}

#[cfg(test)]
mod tests;
