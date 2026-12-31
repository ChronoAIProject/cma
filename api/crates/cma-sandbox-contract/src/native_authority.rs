//! Exact equality for ordered native Claim authority fields.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimField<'a> {
    Absent,
    Present,
    Count(usize),
    Flag(bool),
    Number(u64),
    Signed(i32),
    Text(&'a str),
}

/// Compare both complete ordered authority projections, including option and collection boundaries.
// Rule — Compare ordered authority fields by length, variant and exact value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_identity(left, right, result)))]
pub fn same_claim_fields(left: &[ClaimField<'_>], right: &[ClaimField<'_>]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(),
            left.len() == right.len(),
            forall|i: int| 0 <= i < index ==> claim_field_eq(#[trigger] left@[i], right@[i]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        use ClaimField::*;
        let equal = match (&left[index], &right[index]) {
            (Absent, Absent) | (Present, Present) => true,
            (Count(a), Count(b)) => a == b,
            (Flag(a), Flag(b)) => a == b,
            (Number(a), Number(b)) => a == b,
            (Signed(a), Signed(b)) => a == b,
            (Text(a), Text(b)) => *a == *b,
            _ => false,
        };
        if !equal {
            return false;
        }
        index += 1;
    }
    true
}
