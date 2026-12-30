#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_point_rules_spec.rs");

#[cfg(not(verus_keep_ghost))]
use runtime_proofs::proof;

#[cfg(not(verus_keep_ghost))]
mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

/// Point requests name up to 32 original rows in strictly increasing order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures captured_point_sequences(sequences@, through, valid)))]
pub fn permits_point_sequences(sequences: &[u64], through: u64) -> bool {
    if sequences.is_empty() || sequences.len() > 32 {
        return false;
    }
    let mut index = 0;
    let mut previous = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sequences.len(), 1 <= sequences.len() <= 32,
            previous == if index == 0 { 0 } else { sequences@[index as int - 1] },
            forall |i: int| 0 <= i < index ==> #[trigger] admissible_point_sequence(sequences@, through, i),
        decreases sequences.len() - index
    ))]
    while index < sequences.len() {
        let sequence = sequences[index];
        if sequence <= previous || sequence > through {
            proof! {
                assert(!admissible_point_sequence(sequences@, through, index as int));
            }
            return false;
        }
        proof! {
            assert(admissible_point_sequence(sequences@, through, index as int));
        }
        previous = sequence;
        index += 1;
    }
    true
}
