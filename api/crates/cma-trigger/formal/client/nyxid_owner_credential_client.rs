use cma_trigger::nyxid::owner_credential_rules::{owner_credential, OwnerCredentialRefusal};
use vstd::prelude::*;

verus! {

pub fn check_owner_credential(credential: u64) {
    let present = owner_credential(Ok::<_, u8>(Some(credential)));
    assert(present == Ok(credential));
    let example = owner_credential(Ok::<_, u8>(Some(17u64)));
    assert(example == Ok(17));
    let absent = owner_credential(Ok::<Option<u64>, u8>(None));
    assert(absent == Err(OwnerCredentialRefusal::Missing));
    let failure = owner_credential(Err::<Option<u64>, u8>(19));
    assert(failure == Err(OwnerCredentialRefusal::Unavailable("visitor credential lookup failed"))); // checks owner_credential_result with check_owner_credential in owner_credential_admission_preserves_identity_and_refusals
}
}
