//! Choose retained-ledger operations from observed identity and publication state.

use crate::enforcement::exact_bytes;
use crate::filesystem_rules::descriptor_identity_matches as inode_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_selection_spec.rs");

// Rule — Bind the acquired lock handle to the lock inode observed in its original slot.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures matched == guard_writer_rule(observed, held),
))]
pub fn guard_writer_matches(observed: [(u64, u64); 3], held: (u64, u64)) -> bool {
    inode_matches(observed[2].0, observed[2].1, held.0, held.1)
}

// Rule — Revalidate every originally observed inode before reading the descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures matched == guard_inode_set_rule(observed, original),
))]
pub fn guard_inode_set_matches(observed: [(u64, u64); 3], original: [(u64, u64); 3]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 3,
            forall |i: int| 0 <= i < index ==> #[trigger] observed@[i] == original@[i],
        decreases 3 - index,
    ))]
    while index < observed.len() {
        let (device, inode) = observed[index];
        let (original_device, original_inode) = original[index];
        if !inode_matches(device, inode, original_device, original_inode) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardOpening {
    Hold,
    VerifyExisting,
    PublishSuccessor,
}

// Rule — Open only the admitted store and select a new barrier only at a later generation.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures guard_opening_rule(store, original, previous, born, configured, action),
))]
pub fn guard_opening(
    store: Option<&[u8]>,
    original: &[u8],
    previous: u64,
    born: u64,
    configured: u64,
) -> GuardOpening {
    let Some(store) = store else {
        return GuardOpening::Hold;
    };
    if !exact_bytes(store, original) || previous < born || previous > configured {
        GuardOpening::Hold
    } else if previous == configured {
        GuardOpening::VerifyExisting
    } else {
        GuardOpening::PublishSuccessor
    }
}

// Rule — The database directory is first. Every other guarded path is a singly linked regular file.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures accepted == guard_path_metadata_rule(slot, is_directory, is_file, links),
))]
pub fn guard_path_metadata(slot: usize, is_directory: bool, is_file: bool, links: u64) -> bool {
    if slot == 0 {
        is_directory
    } else {
        is_file && links == 1
    }
}
