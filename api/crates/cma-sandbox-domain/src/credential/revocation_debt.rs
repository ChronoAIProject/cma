use super::{SandboxCredentialAuthority, SandboxRevokeDebt};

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

/// Apply the admitted delivery's writes to the candidate and advance its revision.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures live_credential_publication_rule(
    old(current), old(pending), old(debts)@, old(updated_at)@, *old(revision),
    final(current), final(pending), final(debts)@, final(updated_at)@, *final(revision),
    previous_key@, at@, applied,
)))]
pub fn apply_live_credential_delivery(
    current: &mut Option<SandboxCredentialAuthority>,
    pending: &mut Option<SandboxCredentialAuthority>,
    debts: &mut Vec<SandboxRevokeDebt>,
    updated_at: &mut String,
    revision: &mut u64,
    previous_key: String,
    at: String,
) -> bool {
    let next_revision = match revision.checked_add(1) {
        Some(next_revision) => next_revision,
        None => return false,
    };
    append_revocation_debt(debts, previous_key, at.clone());
    *current = pending.take();
    *updated_at = at;
    *revision = next_revision;
    true
}

/// Replace the credential on a private Revive candidate, retaining any distinct previous key.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures revive_credential_publication_rule(
    old(current), *old(generation), *old(delivered), old(debts)@,
    final(current), *final(generation), *final(delivered), final(debts)@,
    replacement, at@, applied,
)))]
pub fn apply_revive_credential_replacement(
    current: &mut Option<SandboxCredentialAuthority>,
    generation: &mut u64,
    delivered: &mut bool,
    debts: &mut Vec<SandboxRevokeDebt>,
    replacement: SandboxCredentialAuthority,
    at: &str,
) -> bool {
    if let Some(previous) = current.as_ref() {
        if previous.provider_key_id.as_str() == replacement.provider_key_id.as_str() {
            return false;
        }
    }
    if let Some(previous) = current.take() {
        append_revocation_debt(debts, previous.provider_key_id, at.to_owned());
    }
    *generation = replacement.generation;
    *current = Some(replacement);
    *delivered = true;
    true
}
