//! Admit only the original inventory scopes and record names used by migration.

use serde::{Deserialize, Serialize};

use crate::enforcement::{bytes_at, exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub enum InventoryKind {
    Authority,
    Journal,
    Workspace,
    Installation,
    Ownership,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryName {
    Canonical,
    Temporary,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GenerationDirectory {
    Other,
    Generation(u64),
    Invalid,
}

// Rule — The same three journal limits apply to reads during import.
#[cfg_attr(verus_keep_ghost, verus_spec(maximum =>
    ensures inventory_record_limit_rule(kind, authority, journal, workspace, maximum),
))]
pub fn inventory_record_limit(
    kind: InventoryKind,
    authority: u64,
    journal: u64,
    workspace: u64,
) -> u64 {
    match kind {
        InventoryKind::Authority => authority,
        InventoryKind::Journal => journal,
        InventoryKind::Workspace => workspace,
        InventoryKind::Installation => 2 * 1024 * 1024,
        InventoryKind::Ownership => 4096,
    }
}

// Rule — A retained row consumes at least its fixed metadata allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures inventory_metadata_row_rule(count, metadata_limit, allowed),
))]
pub fn inventory_metadata_row_fits(count: usize, metadata_limit: usize) -> bool {
    count < metadata_limit / 512
}

// Rule — Accept exactly the legacy temporary filename grammar and inclusive size bound.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures inventory_temporary_rule(name@, prefix@, bound, allowed),
))]
pub fn inventory_temporary_name(name: &[u8], prefix: &[u8], bound: usize) -> bool {
    if name.len() > bound
        || name.len() < 4
        || !bytes_at(name, prefix, 0)
        || !bytes_at(name, b".tmp", name.len() - 4)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= name@.len() <= bound,
            matches_at(name@, prefix@, 0),
            matches_at(name@, b".tmp"@, name@.len() - 4),
            forall|i: int| 0 <= i < index ==> inventory_name_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Use the record kind to recognize canonical and temporary names.
#[cfg_attr(verus_keep_ghost, verus_spec(class =>
    ensures inventory_record_name_rule(kind, name@, class),
))]
pub fn inventory_record_name(kind: InventoryKind, name: &[u8]) -> InventoryName {
    let (canonical, prefix, bound): (bool, &[u8], usize) = match kind {
        InventoryKind::Authority => (canonical_journal_name(name), b".authority-", 128),
        InventoryKind::Journal => (canonical_journal_name(name), b".mutation-journal-", 240),
        InventoryKind::Workspace => (canonical_journal_name(name), b".workspace-journal-", 240),
        InventoryKind::Installation => (exact_bytes(name, b"install-v2.json"), b".install-", 128),
        InventoryKind::Ownership => (exact_bytes(name, b"binding.json"), b".home-", 42),
    };
    if canonical {
        InventoryName::Canonical
    } else if inventory_temporary_name(name, prefix, bound) {
        InventoryName::Temporary
    } else {
        InventoryName::Invalid
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(canonical =>
    ensures inventory_journal_name_rule(name@, canonical),
))]
pub fn canonical_journal_name(name: &[u8]) -> bool {
    if name.len() != 69 || !bytes_at(name, b".json", 64) {
        return false;
    }
    let (stem, _) = name.split_at(64);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stem@ =~= name@.subrange(0, 64));
    }
    lower_hex(stem, 64)
}

// Rule — Only a nonzero, canonically written generation at or below the current one is historical.
#[cfg_attr(verus_keep_ghost, verus_spec(directory =>
    ensures inventory_generation_rule(name@, current, directory),
))]
pub fn inventory_generation_directory(name: &[u8], current: u64) -> GenerationDirectory {
    if !bytes_at(name, b"process-generation-", 0) {
        return GenerationDirectory::Other;
    }
    let (_, digits) = name.split_at(19);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(digits@ =~= name@.subrange(19, name@.len() as int));
    }
    if digits.is_empty() || !matches!(digits[0], b'1'..=b'9') {
        return GenerationDirectory::Invalid;
    }
    let mut index = 0;
    let mut generation = Some(0u64);
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            digits@ =~= name@.subrange(19, name@.len() as int),
            matches_at(name@, b"process-generation-"@, 0),
            0 < digits@.len(),
            b'1' <= digits@[0] <= b'9',
            index <= digits@.len(),
            match generation {
                Some(number) => number == decimal_prefix(digits@, index as int),
                None => decimal_prefix(digits@, index as int) > u64::MAX,
            },
            forall|i: int| 0 <= i < index ==> decimal_digit(#[trigger] digits@[i]),
        decreases digits@.len() - index,
    ))]
    while index < digits.len() {
        let digit = digits[index];
        if !matches!(digit, b'0'..=b'9') {
            return GenerationDirectory::Invalid;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(decimal_prefix, 1);
            assert(decimal_prefix(digits@, index as int + 1)
                == 10 * decimal_prefix(digits@, index as int) + digit - b'0');
        }
        if let Some(previous) = generation {
            let next = previous as u128 * 10 + (digit - b'0') as u128;
            generation = if next <= u64::MAX as u128 {
                Some(next as u64)
            } else {
                None
            };
        }
        index += 1;
    }
    match generation {
        Some(number) if number <= current => GenerationDirectory::Generation(number),
        _ => GenerationDirectory::Invalid,
    }
}
