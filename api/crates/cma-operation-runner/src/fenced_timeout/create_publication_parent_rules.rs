//! Admit Create companions only after an applied write and the original parent.

use super::Confirmed;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_publication_parent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreatePublicationParent<'a, R, P> {
    Written {
        write: Confirmed<()>,
        snapshot: Option<R>,
    },
    Decoded {
        original: &'a P,
        retained: &'a P,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreatePublicationParentStep<R> {
    Return(Confirmed<()>),
    Decode(R),
    Conflict,
    Publish,
}

/// Preserve a guarded write refusal without decoding the parent. Only an
/// applied write with the exact original parent authorizes companion writes.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires create_publication_parent_one_answer(observation, same),
    ensures create_publication_parent_result(observation, same, step),
))]
pub fn create_publication_parent<'a, R, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observation: CreatePublicationParent<'a, R, P>,
    same: F,
) -> CreatePublicationParentStep<R> {
    use CreatePublicationParentStep::{Conflict, Decode, Publish, Return};

    match observation {
        CreatePublicationParent::Written {
            write: Confirmed::Applied(()),
            snapshot,
        } => match snapshot {
            Some(row) => Decode(row),
            None => Conflict,
        },
        CreatePublicationParent::Written { write, .. } => Return(write),
        CreatePublicationParent::Decoded { original, retained } => {
            if same(original, retained) {
                Publish
            } else {
                Conflict
            }
        }
    }
}
