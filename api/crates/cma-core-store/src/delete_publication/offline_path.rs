//! Admit the original single-component Agent home slot for offline cleanup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("offline_path_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures offline_delete_slot_rule(slot@, valid)))]
pub fn offline_delete_slot(slot: &[u8]) -> bool {
    if slot.is_empty()
        || (slot.len() == 1 && slot[0] == b'.')
        || (slot.len() == 2 && slot[0] == b'.' && slot[1] == b'.')
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slot.len(),
            !slot.is_empty(),
            !(slot.len() == 1 && slot@[0] == b'.'),
            !(slot.len() == 2 && slot@[0] == b'.' && slot@[1] == b'.'),
            forall |i: int| 0 <= i < index ==> slot@[i] != b'/',
        decreases slot.len() - index,
    ))]
    while index < slot.len() {
        if slot[index] == b'/' {
            return false;
        }
        index += 1;
    }
    true
}
