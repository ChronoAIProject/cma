//! Admit a sealed migration plan only against its pinned source and inventory.

use crate::enforcement::{bytes_at, exact_bytes};
use crate::filesystem_rules::PathPart;
use crate::ledger_descriptor::descriptor_path_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_seal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SealHeader<'a> {
    pub format: &'a [u8],
    pub admission: &'a [u8],
    pub writer_exclusion: &'a [u8],
    pub plan_digest: &'a [u8],
    pub files: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PlanOrigin<'a> {
    pub sandbox: &'a [u8],
    pub home: Option<&'a [u8]>,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PlanHeader<'a> {
    pub format: &'a [u8],
    pub admission: &'a [u8],
    pub writer_exclusion: &'a [u8],
    pub observed_digest: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PlanPaths<'a> {
    pub home: &'a [PathPart<'a>],
    pub state: &'a [PathPart<'a>],
    pub transfer: &'a [PathPart<'a>],
}

// Rule — Only the retained seal version, held admission, exclusion status and exact pin identify the original plan.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_header_rule(header, expected@, max_files, accepted),
))]
pub fn seal_header_matches(header: SealHeader<'_>, expected: &[u8], max_files: usize) -> bool {
    exact_bytes(header.format, b"runtime-ledger-plan-seal-v1")
        && exact_bytes(header.admission, b"import_held")
        && exact_bytes(header.writer_exclusion, b"unproved")
        && exact_bytes(header.plan_digest, expected)
        && header.files <= max_files
}

// Rule — The recalculated digest and all on-disk plan header fields must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_plan_header_rule(plan, expected@, accepted),
))]
pub fn seal_plan_header_matches(plan: PlanHeader<'_>, expected: &[u8]) -> bool {
    exact_bytes(plan.observed_digest, expected)
        && exact_bytes(plan.format, b"runtime-ledger-plan-v1")
        && exact_bytes(plan.admission, b"import_held")
        && exact_bytes(plan.writer_exclusion, b"unproved")
}

// Rule — Recovery uses the original Sandbox, optional home identity and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_plan_origin_rule(plan, local, accepted),
))]
pub fn seal_plan_origin_matches(plan: PlanOrigin<'_>, local: PlanOrigin<'_>) -> bool {
    if plan.generation != local.generation || !exact_bytes(plan.sandbox, local.sandbox) {
        return false;
    }
    match (plan.home, local.home) {
        (None, None) => true,
        (Some(a), Some(b)) => exact_bytes(a, b),
        _ => false,
    }
}

// Rule — Preserve the home, state and transfer paths in that order without cross-wiring them.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_plan_paths_rule(plan, local, accepted),
))]
pub fn seal_plan_paths_match(plan: PlanPaths<'_>, local: PlanPaths<'_>) -> bool {
    descriptor_path_matches(plan.home, local.home)
        && descriptor_path_matches(plan.state, local.state)
        && descriptor_path_matches(plan.transfer, local.transfer)
}

// Rule — The seal names the exact inventory digest and number of records.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_inventory_rule(digest@, count, expected_digest@, expected_count, accepted),
))]
pub fn seal_inventory_matches(
    digest: &[u8],
    count: usize,
    expected_digest: &[u8],
    expected_count: usize,
) -> bool {
    count == expected_count && exact_bytes(digest, expected_digest)
}

// Rule — The sealed directory contains the record files and both metadata files.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_directory_count_rule(names, records, accepted),
))]
pub fn seal_directory_count_matches(names: usize, records: usize) -> bool {
    names.checked_sub(2) == Some(records)
}

// Rule — The final two entries after the records are the plan followed by its seal.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_metadata_names_rule(plan@, seal@, accepted),
))]
pub fn seal_metadata_names_match(plan: &[u8], seal: &[u8]) -> bool {
    exact_bytes(plan, b"plan.json") && exact_bytes(seal, b"sealed.json")
}

// Rule — Inspect only privately owned directories.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_directory_privacy_rule(uid, owner, mode, accepted),
))]
pub fn seal_directory_is_private(uid: u32, owner: u32, mode: u32) -> bool {
    uid == owner && mode & 0o077 == 0
}

// Rule — Every record name carries the exact zero-based index as eight decimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures seal_record_name_rule(index, name@, accepted),
))]
pub fn seal_record_name_matches(index: usize, name: &[u8]) -> bool {
    if name.len() != 15 || !bytes_at(name, b".record", 8) {
        return false;
    }
    let mut offset = 0;
    let mut value = Some(0u64);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= 8,
            name@.len() == 15,
            matches_at(name@, b".record"@, 8),
            match value {
                Some(number) => number == decimal_prefix(name@, offset as int),
                None => decimal_prefix(name@, offset as int) > u64::MAX,
            },
            forall|i: int| 0 <= i < offset ==> decimal_digit(#[trigger] name@[i]),
        decreases 8 - offset,
    ))]
    while offset < 8 {
        let byte = name[offset];
        if !matches!(byte, b'0'..=b'9') {
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(decimal_prefix, 1);
            assert(decimal_prefix(name@, offset as int + 1)
                == 10 * decimal_prefix(name@, offset as int) + byte - b'0');
        }
        if let Some(previous) = value {
            let next = previous as u128 * 10 + (byte - b'0') as u128;
            value = if next <= u64::MAX as u128 {
                Some(next as u64)
            } else {
                None
            };
        }
        offset += 1;
    }
    match value {
        Some(number) => number as u128 == index as u128,
        None => false,
    }
}
