//! Deterministic decisions for qualification. Observations and effects stay in the caller.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Eighteen workers on four CPUs made RSS readings noisy. Four persistent
// workers still exercise foreign frees within the qualification envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORKERS: usize = 4;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BLOCKS: usize = 128;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WARMUP: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ROUNDS: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETAINED_LIMIT_KIB: usize = 24 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEADLINE_SECS: u64 = 120;

pub const RSS_PREFIX: &[u8] = b"VmRSS:";
pub const AFFINITY_PREFIX: &[u8] = b"Cpus_allowed_list:";

// Rule — A status field starts with the entire supplied prefix, byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures status_prefix_rule(line@, prefix@, matched)))]
pub fn status_has_prefix(line: &[u8], prefix: &[u8]) -> bool {
    if line.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= prefix.len() <= line.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] prefix@[i]) == line@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if prefix[index] != line[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Select the earliest matching status field at the start of a line.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures first_status_field_rule(status@, prefix@, start)))]
pub fn first_status_field(status: &[u8], prefix: &[u8]) -> Option<usize> {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= status.len(),
            forall |previous: int| 0 <= previous < start ==>
                !#[trigger] status_field_at(status@, prefix@, previous),
        decreases status.len() - start
    ))]
    while start < status.len() {
        if (start == 0 || status[start - 1] == b'\n')
            && status_has_prefix(status.split_at(start).1, prefix)
        {
            return Some(start);
        }
        start += 1;
    }
    None
}

// Rule — End the field at its first newline, or at the end of the status bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures status_line_end_rule(bytes@, end)))]
pub fn status_line_end(bytes: &[u8]) -> usize {
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= bytes.len(),
            forall |i: int| 0 <= i < end ==> #[trigger] bytes@[i] != 10,
        decreases bytes.len() - end
    ))]
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    end
}

// Rule — Locate the start of the final exact kB suffix in a trimmed value.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures kib_suffix_rule(value@, end)))]
pub fn kib_value_end(value: &[u8]) -> Option<usize> {
    let len = value.len();
    if len >= 2 && value[len - 2] == b'k' && value[len - 1] == b'B' {
        Some(len - 2)
    } else {
        None
    }
}

// Rule — Parse one or more ASCII decimal digits after an optional plus and reject usize overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decimal_rule(bytes@, result)))]
pub fn parse_decimal(bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    let first = if len != 0 && bytes[0] == b'+' { 1 } else { 0 };
    if first == len {
        return None;
    }
    let mut index = first;
    let mut value = Some(0usize);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            first == decimal_start(bytes@),
            first < len == bytes.len(),
            first <= index <= len,
            match value {
                Some(number) => number as nat == decimal_value(bytes@, first as int, index as int),
                None => decimal_value(bytes@, first as int, index as int) > usize::MAX,
            },
            forall |i: int| first <= i < index ==> 48 <= #[trigger] bytes@[i] <= 57,
        decreases len - index
    ))]
    while index < len {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            return None;
        }
        let digit = (byte - b'0') as usize;
        if let Some(number) = value {
            value = if number > (usize::MAX - digit) / 10 {
                None
            } else {
                Some(number * 10 + digit)
            };
        }
        index += 1;
    }
    value
}

// Rule — An observed boundary is quiescent exactly when no payload blocks remain live.
#[cfg_attr(verus_keep_ghost, verus_spec(quiescent => ensures live_blocks_rule(live, quiescent)))]
pub fn no_live_blocks(live: usize) -> bool {
    live == 0
}

// Rule — Completion must occur strictly before the whole-second deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(in_time => ensures deadline_rule(elapsed_seconds, in_time)))]
pub fn before_deadline(elapsed_seconds: u64) -> bool {
    elapsed_seconds < DEADLINE_SECS
}

// Rule — Retained growth is zero at or below the warm baseline and the increase above it.
#[cfg_attr(verus_keep_ghost, verus_spec(growth => ensures retained_growth_rule(baseline, rss, growth)))]
pub fn retained_growth(baseline: usize, rss: usize) -> usize {
    rss.saturating_sub(baseline)
}

// Rule — Retention may equal the limit and must refuse the first KiB above it.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retention_limit_rule(retained, accepted)))]
pub fn within_retention_limit(retained: usize) -> bool {
    retained <= RETAINED_LIMIT_KIB
}

// Rule — Report the exact retention reading only when growth is over the cap.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures retention_refusal_rule(baseline, rss, refusal)))]
pub fn retention_refusal(baseline: usize, rss: usize) -> Option<usize> {
    let growth = retained_growth(baseline, rss);
    if within_retention_limit(growth) {
        None
    } else {
        Some(growth)
    }
}

// Rule — The bounded workload cycles through the eleven sizes and chooses alignment and growth by item index.
#[cfg_attr(verus_keep_ghost, verus_spec(
    dimensions =>
    requires round < ROUNDS, worker < WORKERS, item < BLOCKS,
    ensures block_dimensions_rule(round, worker, item, dimensions),
))]
pub fn block_dimensions(round: usize, worker: usize, item: usize) -> (usize, usize, bool) {
    let sizes = [31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16351, 32735];
    let size = sizes[(item + worker + round) % 11];
    let alignment = if item.is_multiple_of(7) { 64 } else { 8 };
    (size, alignment, item.is_multiple_of(3))
}

// Rule — The candidate grown size adds exactly seven bytes when the sum fits usize.
#[cfg_attr(verus_keep_ghost, verus_spec(grown => ensures grown_size_rule(size, grown)))]
pub fn grown_size(size: usize) -> Option<usize> {
    if size > usize::MAX - 7 {
        None
    } else {
        Some(size + 7)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocationStep<T> {
    Refuse,
    Keep(T),
    Resize(T),
}

// Rule — A null allocation always refuses qualification; only a live, selected block is resized.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures allocation_step_rule(allocated, grow, next)))]
pub fn allocation_step<T>(allocated: Option<T>, grow: bool) -> AllocationStep<T> {
    match allocated {
        None => AllocationStep::Refuse,
        Some(block) if grow => AllocationStep::Resize(block),
        Some(block) => AllocationStep::Keep(block),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Checkpoint {
    None,
    Baseline,
    Retention,
}

// Rule — Establish the baseline after warmup and sample retention every 512 completed rounds thereafter.
#[cfg_attr(verus_keep_ghost, verus_spec(
    chosen =>
    requires 1 <= completed <= ROUNDS,
    ensures checkpoint_rule(completed, chosen),
))]
pub fn checkpoint(completed: usize) -> Checkpoint {
    if completed == WARMUP {
        Checkpoint::Baseline
    } else if completed.is_multiple_of(512) {
        Checkpoint::Retention
    } else {
        Checkpoint::None
    }
}

// Rule — Keep the greatest retained growth observed at any measured round.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures peak_retention_rule(peak, growth, retained)))]
pub fn peak_retention(peak: usize, growth: usize) -> usize {
    if peak < growth {
        growth
    } else {
        peak
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionError<E> {
    Reported(E),
    WorkerPanicked,
}

// Rule — After joining, preserve an exercise error first, then a worker panic, then a final sample error.
#[cfg_attr(verus_keep_ghost, verus_spec(
    result => ensures completion_rule(exercised, worker_failed, sampled, result),
))]
pub fn complete_workers<E>(
    exercised: Result<usize, E>,
    worker_failed: bool,
    sampled: Result<usize, E>,
) -> Result<(usize, usize), CompletionError<E>> {
    match exercised {
        Err(error) => Err(CompletionError::Reported(error)),
        Ok(_) if worker_failed => Err(CompletionError::WorkerPanicked),
        Ok(baseline) => match sampled {
            Err(error) => Err(CompletionError::Reported(error)),
            Ok(rss) => Ok((baseline, rss)),
        },
    }
}
