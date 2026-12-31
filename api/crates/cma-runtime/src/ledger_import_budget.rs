//! Account for migration inventory reads without resetting the original budget.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_budget_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Charge<T> {
    Overflow,
    Within(T),
    Exceeds(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EntryRefusal {
    Overflow,
    Entries,
    Metadata,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EntryCharge {
    pub entries: usize,
    pub metadata: usize,
    pub refusal: Option<EntryRefusal>,
}

// Rule — Charge one entry and its full metadata before checking either configured limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures import_entry_rule(entries, metadata, name, max_entries, max_metadata, result),
))]
pub fn charge_import_entry(
    entries: usize,
    metadata: usize,
    name: usize,
    max_entries: usize,
    max_metadata: usize,
) -> EntryCharge {
    let Some(count) = entries.checked_add(1) else {
        return EntryCharge {
            entries,
            metadata,
            refusal: Some(EntryRefusal::Overflow),
        };
    };
    let total = match charge_import_metadata(metadata, name, max_metadata) {
        Charge::Overflow => {
            return EntryCharge {
                entries: count,
                metadata,
                refusal: Some(EntryRefusal::Overflow),
            };
        }
        Charge::Within(total) | Charge::Exceeds(total) => total,
    };
    let refusal = if count > max_entries {
        Some(EntryRefusal::Entries)
    } else if total > max_metadata {
        Some(EntryRefusal::Metadata)
    } else {
        None
    };
    EntryCharge {
        entries: count,
        metadata: total,
        refusal,
    }
}

// Rule — A path or name consumes twice its byte length plus the fixed record allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(charged =>
    ensures import_metadata_rule(metadata, bytes, maximum, charged),
))]
pub fn charge_import_metadata(metadata: usize, bytes: usize, maximum: usize) -> Charge<usize> {
    let Some(bytes) = bytes.checked_mul(2) else {
        return Charge::Overflow;
    };
    let Some(charge) = bytes.checked_add(512) else {
        return Charge::Overflow;
    };
    let Some(total) = metadata.checked_add(charge) else {
        return Charge::Overflow;
    };
    if total <= maximum {
        Charge::Within(total)
    } else {
        Charge::Exceeds(total)
    }
}

// Rule — Charge all bytes in the next read and preserve the charged total at a limit refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(charged =>
    ensures import_read_rule(previous, bytes, maximum, charged),
))]
pub fn charge_import_read(previous: u64, bytes: u64, maximum: u64) -> Charge<u64> {
    let Some(total) = previous.checked_add(bytes) else {
        return Charge::Overflow;
    };
    if total <= maximum {
        Charge::Within(total)
    } else {
        Charge::Exceeds(total)
    }
}

// Rule — An observation at the exact migration deadline remains eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures import_deadline_rule(elapsed, deadline, allowed),
))]
pub fn import_within_deadline(elapsed: u128, deadline: u128) -> bool {
    elapsed <= deadline
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImportLimits {
    pub entries: usize,
    pub bytes: u64,
    pub metadata_bytes: usize,
    pub deadline: (u64, u32),
}

// Rule — The default migration budget keeps 24 MiB for inventory metadata within the 64 MiB working budget.
#[cfg_attr(verus_keep_ghost, verus_spec(limits =>
    ensures default_import_limits_rule(limits),
))]
pub fn default_import_limits() -> ImportLimits {
    ImportLimits {
        entries: 65_536,
        bytes: 2 * 1024 * 1024 * 1024,
        metadata_bytes: 24 * 1024 * 1024,
        deadline: (300, 0),
    }
}

// Rule — Carry the original capacity limits and retain only the time remaining at the second observation.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining =>
    requires import_time_normalized(limits.deadline), import_time_normalized(elapsed),
    ensures remaining_import_limits_rule(limits, elapsed, remaining),
))]
pub fn remaining_import_limits(limits: ImportLimits, elapsed: (u64, u32)) -> ImportLimits {
    let deadline = limits.deadline.0 as u128 * 1_000_000_000 + limits.deadline.1 as u128;
    let elapsed = elapsed.0 as u128 * 1_000_000_000 + elapsed.1 as u128;
    let remaining = deadline.saturating_sub(elapsed);
    ImportLimits {
        deadline: (
            (remaining / 1_000_000_000) as u64,
            (remaining % 1_000_000_000) as u32,
        ),
        ..limits
    }
}
