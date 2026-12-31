//! Read one stored list of identifiers completely or not at all.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("id_list_spec.rs");

/// Rule — A stored list counts only when every entry is readable. One other value refuses the whole list, and the order is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures decoded_ids_rule(stored, decoded)))]
pub fn decoded_ids<T: Copy>(stored: Option<&[Option<T>]>) -> Option<Vec<T>> {
    let Some(entries) = stored else {
        return None;
    };
    let mut decoded = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries@.len(),
            stored == Some(entries),
            decoded@.len() == index,
            forall|i: int| 0 <= i < index ==> #[trigger] entries@[i] == Some(decoded@[i]),
        decreases entries@.len() - index,
    ))]
    while index < entries.len() {
        match entries[index] {
            Some(id) => decoded.push(id),
            None => return None,
        }
        index += 1;
    }
    Some(decoded)
}
