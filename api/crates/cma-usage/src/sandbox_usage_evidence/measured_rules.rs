use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredBindingClaim<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub physical_key: &'a str,
    pub range: Range,
}

// Rule — Distinct bindings cannot share the same physical device in the same measured minute when either claim names the requested Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == measured_disjoint_rule(claims@, sandbox, minute)))]
pub fn measured_bindings_disjoint(
    claims: &[MeasuredBindingClaim<'_>],
    sandbox: &str,
    minute: Range,
) -> bool {
    let mut left = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant left <= claims.len(),
            forall |i: int, j: int| #![trigger claims@[i], claims@[j]]
                0 <= i < left && 0 <= j < claims.len()
                ==> !measured_claim_conflict(claims@[i], claims@[j], sandbox, minute),
        decreases claims.len() - left,
    ))]
    while left < claims.len() {
        let own = claims[left];
        if own.sandbox == sandbox {
            let mut right = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant left < claims.len(), right <= claims.len(), own == claims@[left as int],
                    own.sandbox@ == sandbox@,
                    forall |i: int, j: int| #![trigger claims@[i], claims@[j]]
                        0 <= i < left && 0 <= j < claims.len()
                        ==> !measured_claim_conflict(claims@[i], claims@[j], sandbox, minute),
                    forall |j: int| 0 <= j < right
                        ==> !measured_claim_conflict(own, #[trigger] claims@[j], sandbox, minute),
                decreases claims.len() - right,
            ))]
            while right < claims.len() {
                let other = claims[right];
                if own.id != other.id
                    && own.physical_key == other.physical_key
                    && own.range.intersect(other.range).intersect(minute).seconds() > 0
                {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(measured_claim_conflict(own, other, sandbox, minute));
                    }
                    return false;
                }
                right += 1;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: int, j: int| 0 <= i <= left && 0 <= j < claims.len()
                implies !measured_claim_conflict(claims@[i], claims@[j], sandbox, minute) by {
                if i == left {
                    assert(!measured_claim_conflict(own, claims@[j], sandbox, minute));
                }
            }
        }
        left += 1;
    }
    true
}
