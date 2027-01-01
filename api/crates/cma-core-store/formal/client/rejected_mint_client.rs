use cma_core_store::credential_issuance::{rejected_mint_rules::*, IssuanceState};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn check_rejected_mint_bound(name: &str, other: &str)
    requires other@ != name@,
{
    let mint = MintedCredential {
        prepared: true, state: IssuanceState::Unknown, sandboxes: (name, name),
        owners: (name, name), generations: (2, 2), managed: true, key_valid: true,
    };
    let bound = rejected_mint_bound(mint);
    let accepted = rejected_mint_bound(MintedCredential { state: IssuanceState::Accepted, ..mint });
    let unrecorded = rejected_mint_bound(MintedCredential { prepared: false, ..mint });
    assert(bound && !accepted && !unrecorded);
    let sandbox = rejected_mint_bound(MintedCredential { sandboxes: (name, other), ..mint });
    let generation = rejected_mint_bound(MintedCredential { generations: (2, 3), ..mint });
    let supplied = rejected_mint_bound(MintedCredential { managed: false, ..mint });
    let malformed = rejected_mint_bound(MintedCredential { key_valid: false, ..mint });
    assert(!sandbox && !generation && !supplied && !malformed);
    let owner = rejected_mint_bound(MintedCredential { owners: (name, other), ..mint });
    assert(!owner); // checks rejected_mint_bound_rule with check_rejected_mint_bound in rejected_mint::a_refused_credential_belongs_to_its_own_request
}

fn check_late_key_free(key: &str, other: &str)
    requires other@ != key@,
{
    let empty = late_key_free(false, None, key);
    let same = late_key_free(true, Some(key), key);
    let taken = late_key_free(true, Some(other), key);
    assert(empty && same && !taken);
    let unreadable = late_key_free(true, None, key);
    assert(!unreadable); // checks late_key_free_rule with check_late_key_free in rejected_mint::a_stored_late_key_keeps_its_place
}

fn check_rejected_mint_custody() {
    let read = rejected_mint_custody(true, None);
    let moved = rejected_mint_custody(false, None);
    let other = rejected_mint_custody(false, Some(false));
    assert(read is ReadCredential && moved is Taken && other is Taken);
    let free = rejected_mint_custody(true, Some(false));
    let used = rejected_mint_custody(true, Some(true));
    assert(free is Unaccepted && used is Taken); // checks rejected_mint_custody_rule with check_rejected_mint_custody in rejected_mint::a_used_credential_is_never_revoked
}

fn check_late_key_recorded() {
    let one = late_key_recorded(1);
    let none = late_key_recorded(0);
    let two = late_key_recorded(2);
    assert(one && !none && !two); // checks late_key_recorded_rule with check_late_key_recorded in rejected_mint::a_late_key_is_written_on_one_issuance
}

type End = LateKeyEnd<u8, u16, u32>;
type Next = LateKeyNext<u8, u16, u32>;

fn check_late_key_next(issuance: u8, refusal: u16, error: u32) {
    let none = late_key_next(End::NoQueue);
    let refused = late_key_next(End::Refused(refusal));
    let again = late_key_next(End::Driver { transient: true, error });
    let broken = late_key_next(End::Driver { transient: false, error });
    assert(none is Settled && refused == Next::Refused(refusal));
    assert(again == Next::Again(error) && broken == Next::Unavailable(error));
    let kept = late_key_next(End::Sent { outcome: CommitResolution::Committed, issuance });
    let retry = late_key_next(End::Sent { outcome: CommitResolution::Retry(error), issuance });
    let failed = late_key_next(End::Sent { outcome: CommitResolution::Failed(error), issuance });
    assert(kept is Settled && retry == Next::Again(error) && failed == Next::Unavailable(error));
    let unknown = late_key_next(End::Sent { outcome: CommitResolution::Unknown(error), issuance });
    assert(unknown == Next::Read { error, issuance }); // checks late_key_next_rule with check_late_key_next in rejected_mint::an_unknown_commit_is_only_read
}

}
