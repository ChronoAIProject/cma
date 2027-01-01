//! Validate a consent chain and identify the only scope that can be current.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("consent_chain_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_floor_readable(floor, result)))]
pub fn read_consent_chain(floor: u64) -> bool {
    floor != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConsentRowCheck {
    Custody {
        same_owner: bool,
        same_sandbox: bool,
    },
    Scope {
        same_services: bool,
        stored_floor: Option<u64>,
        current_floor: u64,
    },
    Links {
        repeated_parent: bool,
        duplicate_id: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_row_exact(check, result)))]
pub fn consent_row_allows(check: ConsentRowCheck) -> bool {
    match check {
        ConsentRowCheck::Custody {
            same_owner,
            same_sandbox,
        } => same_owner && same_sandbox,
        ConsentRowCheck::Scope {
            same_services,
            stored_floor,
            current_floor,
        } => same_services && stored_floor == Some(current_floor),
        ConsentRowCheck::Links {
            repeated_parent,
            duplicate_id,
        } => !repeated_parent && !duplicate_id,
    }
}

/// Parent indices name rows in this read. None ends a chain; a missing
/// referenced row has an out-of-range index. A chain must include every row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_leaf_selection(parents@, result)))]
pub fn select_consent_leaf(parents: &[Option<usize>]) -> Result<Option<usize>, ()> {
    let length = parents.len();
    if length == 0 {
        return Ok(None);
    }

    let mut referenced = Vec::with_capacity(length);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length, length == parents.len(), referenced.len() == index,
            forall |i: int| 0 <= i < index ==> !referenced@[i],
        decreases length - index
    ))]
    while index < length {
        referenced.push(false);
        index += 1;
    }

    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length, length == parents.len(), referenced.len() == length,
            forall |i: int| 0 <= i < index ==> #[trigger] parent_in_range(parents@, i),
            forall |i: int| 0 <= i < length ==>
                (referenced@[i] <==> referenced_before(parents@, i, index as int)),
        decreases length - index
    ))]
    while index < length {
        if let Some(parent) = parents[index] {
            if parent >= length {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!parent_in_range(parents@, index as int));
                }
                return Err(());
            }
            referenced[parent] = true;
        }
        index += 1;
    }

    let mut leaf = None;
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length, length == parents.len(), referenced.len() == length,
            valid_parent_indices(parents@),
            forall |i: int| 0 <= i < length ==>
                (referenced@[i] <==> referenced_before(parents@, i, length as int)),
            leaf is Some ==> 0 <= leaf->Some_0 < index && !referenced@[leaf->Some_0 as int],
            forall |i: int| 0 <= i < index && !referenced@[i] ==>
                leaf is Some && i == leaf->Some_0,
        decreases length - index
    ))]
    while index < length {
        if !referenced[index] {
            if leaf.is_some() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(can_be_leaf(parents@, index as int));
                    assert(can_be_leaf(parents@, leaf->Some_0 as int));
                }
                return Err(());
            }
            leaf = Some(index);
        }
        index += 1;
    }
    let Some(leaf) = leaf else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |candidate: int| #[trigger] can_be_leaf(parents@, candidate)
                implies false by {
                assert(!referenced@[candidate]);
            }
        }
        return Err(());
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(can_be_leaf(parents@, leaf as int));
        assert forall |candidate: int| #[trigger] can_be_leaf(parents@, candidate)
            implies candidate == leaf by {
            assert(!referenced@[candidate]);
        }
    }

    let mut node = leaf;
    let mut remaining = length;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant length == parents.len(), length > 0, node < length, remaining <= length,
            valid_parent_indices(parents@), unique_leaf(parents@, leaf as int),
            chain_covers(parents@, node as int, remaining as nat)
                == chain_covers(parents@, leaf as int, length as nat),
        decreases remaining
    ))]
    while remaining > 0 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(parent_in_range(parents@, node as int));
            reveal_with_fuel(chain_covers, 1);
        }
        remaining -= 1;
        match parents[node] {
            None => {
                return if remaining == 0 {
                    Ok(Some(leaf))
                } else {
                    Err(())
                }
            }
            Some(parent) => node = parent,
        }
    }
    Err(())
}
