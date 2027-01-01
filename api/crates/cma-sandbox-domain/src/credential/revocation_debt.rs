use super::SandboxRevokeDebt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revocation_debt_spec.rs");

/// Keep a recorded revocation and its original time, or append the requested key and time once.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures revocation_debt_append_rule(old(debts)@, final(debts)@, provider_key_id@, queued_at@)
))]
pub fn append_revocation_debt(
    debts: &mut Vec<SandboxRevokeDebt>,
    provider_key_id: String,
    queued_at: String,
) {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= debts.len(), debts@ == old(debts)@,
            forall|i: int| 0 <= i < index ==> (#[trigger] debts@[i].provider_key_id)@ != provider_key_id@,
        decreases debts.len() - index,
    ))]
    while index < debts.len() {
        if debts[index].provider_key_id.as_str() == provider_key_id.as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(old(debts)@[index as int].provider_key_id@ == provider_key_id@);
                assert(exists|i: int| 0 <= i < old(debts)@.len()
                    && (#[trigger] old(debts)@[i].provider_key_id)@ == provider_key_id@);
            }
            return;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!(exists|i: int| 0 <= i < old(debts)@.len()
            && (#[trigger] old(debts)@[i].provider_key_id)@ == provider_key_id@));
    }
    debts.push(SandboxRevokeDebt {
        provider_key_id,
        queued_at,
    });
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(debts@.take(old(debts)@.len() as int) =~= old(debts)@);
    }
}
