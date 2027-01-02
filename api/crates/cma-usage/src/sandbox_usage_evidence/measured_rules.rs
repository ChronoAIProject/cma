use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_rules_spec.rs");

#[cfg(not(verus_keep_ghost))]
macro_rules! proof {
    ($($tokens:tt)*) => {};
}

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingObservation<'a> {
    pub claim: MeasuredBindingClaim<'a>,
    pub revision: u64,
    pub schema_version: u32,
    pub proof_version: u32,
    pub valid_from: u64,
    pub valid_until: Option<u64>,
    pub owner: &'a str,
    pub previous_equal: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingIssue {
    EmptyId,
    Revision,
    Schema,
    Proof,
    Reversed,
    Owner,
    Duplicate,
    Overlap,
}

// Rule — Keep the first input refusal before evaluating physical overlap for the measured minute.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_validation_rule(
    rows@, sandbox, owner, minute, result,
)))]
pub fn binding_validation(
    rows: &[BindingObservation<'_>],
    sandbox: &str,
    owner: &str,
    minute: Range,
) -> Result<(), BindingIssue> {
    let mut index = 0;
    let mut claims = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), claims.len() == index,
            forall |i: int| 0 <= i < index ==> binding_row_issue(#[trigger] rows@[i], sandbox, owner) is None,
            forall |i: int| 0 <= i < index ==> #[trigger] claims@[i] == rows@[i].claim,
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row.claim.id.is_empty() {
            return Err(BindingIssue::EmptyId);
        }
        if row.revision == 0 {
            return Err(BindingIssue::Revision);
        }
        if row.schema_version != 1 {
            return Err(BindingIssue::Schema);
        }
        if row.proof_version != 1 {
            return Err(BindingIssue::Proof);
        }
        if let Some(until) = row.valid_until {
            if until < row.valid_from {
                return Err(BindingIssue::Reversed);
            }
        }
        if row.claim.sandbox == sandbox && row.owner != owner {
            return Err(BindingIssue::Owner);
        }
        if matches!(row.previous_equal, Some(false)) {
            return Err(BindingIssue::Duplicate);
        }
        claims.push(row.claim);
        index += 1;
    }
    proof! {
        assert(claims@ =~= rows@.map_values(|row: BindingObservation<'_>| row.claim));
    }
    if !measured_bindings_disjoint(&claims, sandbox, minute) {
        return Err(BindingIssue::Overlap);
    }
    Ok(())
}
