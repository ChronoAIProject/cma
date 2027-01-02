//! Exact identity of retained native Claims and cleanup checkpoints.

use cma_sandbox_contract::native_authority::{
    same_claim_fields,
    ClaimField::{self, Absent, Present, Text},
};
use cma_sandbox_contract::native_pool::NativePoolMember;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_native_identity_spec.rs");

/// Rule — Append the exact recorded Claim metadata to its own request fields.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures retained_claim_metadata(old(fields)@, name, uid, version, sandbox, final(fields)@)
))]
pub fn append_claim_metadata<'a>(
    fields: &mut Vec<ClaimField<'a>>,
    name: &'a str,
    uid: &'a str,
    version: &'a str,
    sandbox: Option<&'a str>,
) {
    fields.push(Text(name));
    fields.push(Text(uid));
    fields.push(Text(version));
    match sandbox {
        None => fields.push(Absent),
        Some(sandbox) => {
            fields.push(Present);
            fields.push(Text(sandbox));
        }
    }
}

/// The complete current request, optional original Claim and ordered member observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedCleanup<'a> {
    pub request: &'a [ClaimField<'a>],
    pub recorded: Option<&'a [ClaimField<'a>]>,
    pub members: &'a [NativePoolMember],
}

/// The captured field streams and the original ordered members of one cleanup record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedCleanupObservation<'a> {
    pub request: Vec<ClaimField<'a>>,
    pub recorded: Option<Vec<ClaimField<'a>>>,
    pub members: &'a [NativePoolMember],
}

impl<'a> RetainedCleanupObservation<'a> {
    /// Projection — Borrow both exact captured field streams and the original members.
    #[cfg_attr(verus_keep_ghost, verus_spec(view =>
        ensures retained_cleanup_view(self, view),
    ))]
    pub fn as_view(&self) -> RetainedCleanup<'_> {
        RetainedCleanup {
            request: self.request.as_slice(),
            recorded: match self.recorded.as_ref() {
                Some(fields) => Some(fields.as_slice()),
                None => None,
            },
            members: self.members,
        }
    }
}

/// Rule — Match the whole cleanup checkpoint, including every ordered member and PVC identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_cleanup_identity(left, right, result),
))]
pub fn same_retained_cleanup(left: RetainedCleanup<'_>, right: RetainedCleanup<'_>) -> bool {
    if !same_claim_fields(left.request, right.request) {
        return false;
    }
    match (left.recorded, right.recorded) {
        (None, None) => {}
        (Some(a), Some(b)) if same_claim_fields(a, b) => {}
        _ => return false,
    }
    let prior = left.members;
    let observed = right.members;
    if prior.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= prior.len(),
            prior.len() == observed.len(),
            prior@ == left.members@,
            observed@ == right.members@,
            forall|i: int| 0 <= i < index ==>
                retained_member_identity(#[trigger] prior@[i]) == retained_member_identity(observed@[i]),
        decreases prior.len() - index,
    ))]
    while index < prior.len() {
        let a = &prior[index];
        let b = &observed[index];
        if a.name.as_str() != b.name.as_str()
            || a.uid.as_str() != b.uid.as_str()
            || match (&a.pvc_uid, &b.pvc_uid) {
                (Some(a), Some(b)) => a.as_str() != b.as_str(),
                (None, None) => false,
                _ => true,
            }
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(retained_member_identity(prior@[index as int])
                    != retained_member_identity(observed@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}
