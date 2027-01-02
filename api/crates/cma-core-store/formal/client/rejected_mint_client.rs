use cma_core_store::retained_provider_readback::{rejected_mint_rules::*, revive_issuance_rules::IssuedCredentialSource};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn check_rejected_mint_bound(name: &str, other: &str)
    requires other@ != name@,
{
    let mint = MintedCredential {
        prepared: true, state: LateMintState::Unknown, sandboxes: (name, name),
        owners: (name, name), generations: (2, 2), source: IssuedCredentialSource::Managed, key_valid: true,
    };
    let bound = rejected_mint_bound(mint);
    let accepted = rejected_mint_bound(MintedCredential { state: LateMintState::Accepted, ..mint });
    let unrecorded = rejected_mint_bound(MintedCredential { prepared: false, ..mint });
    assert(bound && !accepted && !unrecorded);
    let sandbox = rejected_mint_bound(MintedCredential { sandboxes: (name, other), ..mint });
    let generation = rejected_mint_bound(MintedCredential { generations: (2, 3), ..mint });
    let supplied = rejected_mint_bound(MintedCredential { source: IssuedCredentialSource::Provided("supplied"), ..mint });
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

fn check_rejected_issuance_matches(name: &str, other: &str, grant: &[u8], foreign: &[u8])
    requires name@ != other@, grant@ != foreign@,
{
    let authority = IssuedGrant { grant, scope: grant, granted_at_ms: 5, token_generation: Some(2) };
    let expected = IssuanceCustody {
        operation: name, sandbox: name, owner: name, generation: 2, request: Some((name, name)),
        authority: Some(authority), holder: name, fence: 4, created_at: name, state: LateMintState::Unknown,
    };
    let own = rejected_issuance_matches(expected, expected);
    let digest = rejected_issuance_matches(IssuanceCustody { request: Some((name, other)), ..expected }, expected);
    let missing = rejected_issuance_matches(IssuanceCustody { request: None, ..expected }, expected);
    let scope = rejected_issuance_matches(IssuanceCustody { authority: Some(IssuedGrant { scope: foreign, ..authority }), ..expected }, expected);
    let token = rejected_issuance_matches(IssuanceCustody { authority: Some(IssuedGrant { token_generation: None, ..authority }), ..expected }, expected);
    let time = rejected_issuance_matches(IssuanceCustody { created_at: other, ..expected }, expected);
    assert(own && !digest && !missing && !scope && !token && !time); // checks rejected_issuance_matches_rule with check_rejected_issuance_matches in rejected_mint::only_the_next_check_of_an_issuance_may_move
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

fn check_late_key_retry() {
    let first = late_key_retry(0, 5);
    let last = late_key_retry(3, 5);
    let exhausted = late_key_retry(4, 5);
    let overflow = late_key_retry(usize::MAX, 5);
    assert(first == Some(1) && last == Some(4) && exhausted is None && overflow is None); // checks late_key_retry_rule with check_late_key_retry in rejected_mint::transient_late_key_retries_stop_at_the_transaction_limit
}

fn check_late_key_fallback(error: u32) {
    let safe = late_key_fallback(true, error);
    let used = late_key_fallback(false, error);
    assert(safe == Ok(error) && used == Err(error)); // checks late_key_fallback_rule with check_late_key_fallback in rejected_mint::late_key_fallback_preserves_the_original_error
}

fn check_late_key_stage() {
    let queue = late_key_stage(1, None);
    let refused = late_key_stage(0, None);
    let multiple = late_key_stage(2, None);
    let lost = late_key_stage(0, Some(true));
    let absent = late_key_stage(1, Some(false));
    let staged = late_key_stage(1, Some(true));
    assert(queue is Queue && refused is Refuse && multiple is Refuse && lost is Refuse && absent is Refuse && staged is Staged); // checks late_key_stage_rule with check_late_key_stage in rejected_mint::late_key_stage_queues_only_after_one_issuance_write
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
