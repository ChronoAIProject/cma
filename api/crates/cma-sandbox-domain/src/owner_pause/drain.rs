//! Decide whether the complete sequence of Interrupt replies permits a Pause.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("drain_spec.rs");

// Rule — Pause can proceed only when every reply is settled, using each receipt once in reply order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_drain_completion_rule(replies@, result)))]
pub fn credit_drain_completion<R>(mut replies: Vec<Option<R>>) -> Option<Vec<R>> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = replies@; }
    let mut receipts = Vec::with_capacity(replies.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= original.len(),
        replies@.len() == original.len(),
        receipts@.len() == index,
        forall |i: int| 0 <= i < index ==>
            (#[trigger] original[i]) == Some(receipts@[i]),
        forall |i: int| index <= i < original.len() ==> (#[trigger] replies@[i]) == original[i],
        decreases original.len() - index,
    ))]
    while index < replies.len() {
        let mut slot = None;
        std::mem::swap(&mut slot, &mut replies[index]);
        let Some(receipt) = slot else {
            return None;
        };
        receipts.push(receipt);
        index += 1;
    }
    Some(receipts)
}
