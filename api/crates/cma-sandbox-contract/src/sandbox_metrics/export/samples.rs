#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("samples_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SampleMode {
    Raw,
    Reporting,
}

/// Keep the original float bits until the caller's representation is constructed.
pub type ExportSample = (u64, Option<u64>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SIGN: u64 = 0x8000_0000_0000_0000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const POSITIVE_INFINITY: u64 = 0x7ff0_0000_0000_0000;

// Rule — Keep only in-window readings that are stale or finite and nonnegative, including either signed zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == export_reading_rule(from, to, timestamp, bits)))]
pub fn admit_reading(from: u64, to: u64, timestamp: u64, bits: Option<u64>) -> bool {
    let allowed_value = match bits {
        Some(value) => value < POSITIVE_INFINITY || value == SIGN,
        None => true,
    };
    from <= timestamp && timestamp <= to && allowed_value
}

// Rule — Raw samples require a present reading and retain every bit of it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_raw_reading(bits, result)))]
pub fn raw_reading(bits: Option<u64>) -> Result<u64, ()> {
    match bits {
        Some(value) => Ok(value),
        None => Err(()),
    }
}

// Rule — Keep new timestamps, keep the first equal duplicate, and reject a conflicting duplicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_sample_step(mode, first, next, result)))]
pub fn sample_step(mode: SampleMode, first: ExportSample, next: ExportSample) -> Result<bool, ()> {
    if first.0 != next.0 {
        return Ok(true);
    }
    let same = match (first.1, next.1) {
        (Some(left), Some(right)) => {
            left == right
                || (matches!(mode, SampleMode::Reporting)
                    && ((left == 0 && right == SIGN) || (left == SIGN && right == 0)))
        }
        (None, None) => true,
        _ => false,
    };
    if same {
        Ok(false)
    } else {
        Err(())
    }
}

// Rule — Compact adjacent timestamps in place, keeping the first sample of each run, or refuse a run with conflicting readings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_compaction_rule(old(samples)@, mode, final(samples)@, result)))]
pub fn compact_samples(samples: &mut [ExportSample], mode: SampleMode) -> Option<usize> {
    let mut read = 0;
    let mut written = 0;
    let mut previous = None;

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            written <= read <= samples.len(),
            samples@.len() == old(samples)@.len(),
            unread_export_samples(old(samples)@, samples@, written as int),
            samples@.take(written as int) =~= export_run_heads(old(samples)@, read as nat),
            export_sample_prefix_agrees(old(samples)@, mode, read as int),
            previous == export_previous_sample(old(samples)@, read as int),
        decreases samples.len() - read
    ))]
    while read < samples.len() {
        let current = samples[read];
        let retain = match previous {
            Some(previous) => match sample_step(mode, previous, current) {
                Ok(retain) => retain,
                Err(()) => return None,
            },
            None => true,
        };
        if retain {
            samples[written] = current;
            written += 1;
        }
        previous = Some(current);
        read += 1;
    }
    Some(written)
}
