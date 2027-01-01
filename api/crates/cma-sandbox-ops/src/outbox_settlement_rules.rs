//! Compensation retirement publication and stored settlement qualifications.

use std::collections::HashSet;

use cma_sandbox_domain::outbox_debt::{CredentialTarget, DebtResource};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_settlement_rules_spec.rs");

// Rule — The stored envelope must retain both deterministic debt keys, exact Sandbox shard, and a nonnegative attempt counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_envelope_rule(id, key, expected, shard, expected_shard, attempts, result)))]
pub fn debt_envelope(
    id: &str,
    key: &str,
    expected: &str,
    shard: i64,
    expected_shard: i64,
    attempts: i64,
) -> bool {
    id == expected && key == expected && shard == expected_shard && attempts >= 0
}

// Rule — A native origin's Sandbox resource must match its Sandbox, and both fences must be positive and ordered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_origin_lineage_rule(resource, sandbox, admitted, write, result)))]
pub fn debt_origin_lineage(
    resource: &DebtResource,
    sandbox: &str,
    admitted: u64,
    write: u64,
) -> bool {
    let own_sandbox = match resource {
        DebtResource::Sandbox(id) => id.as_str() == sandbox,
        DebtResource::Workspace(_) | DebtResource::Agent(_) => true,
    };
    own_sandbox && admitted > 0 && write >= admitted
}

type SealedRosterKey = (String, String, Option<String>);

macro_rules! credential_roster_key {
    ($target:expr) => {
        match $target {
            CredentialTarget::Key {
                provider_identity,
                provider_key_id,
            } => (provider_identity, provider_key_id, None),
            CredentialTarget::Mint {
                mint_op_id,
                provider_identity,
                request_digest,
            } => (provider_identity, mint_op_id, Some(request_digest)),
        }
    };
}

// Rule — Retain the exact owner and Sandbox and the nonempty, duplicate-free captured target set.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sealed_credential_roster_rule(owner, expected_owner, sandbox, expected_sandbox, captured@, expected@, valid)))]
pub fn sealed_credential_roster(
    owner: &str,
    expected_owner: &str,
    sandbox: &str,
    expected_sandbox: &str,
    captured: Vec<CredentialTarget>,
    expected: Vec<CredentialTarget>,
) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost first = captured@; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost wanted = expected@; }
    let mut remaining_captured = captured;
    let mut remaining_expected = expected;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(obeys_key_model::<SealedRosterKey>());
        assert(obeys_deep_eq::<String>()) by {
            reveal(obeys_deep_eq);
            assert forall |a: &String, b: &String| #[trigger] a.eq_spec(b) <==> a.deep_view() == b.deep_view() by {}
        }
        assert(obeys_deep_eq::<Option<String>>());
        assert(obeys_deep_eq::<SealedRosterKey>());
    }
    if owner != expected_owner || sandbox != expected_sandbox || remaining_captured.is_empty() {
        return false;
    }

    let mut pending: HashSet<SealedRosterKey> = HashSet::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            first == captured@,
            wanted == expected@,
            owner@ == expected_owner@,
            sandbox@ == expected_sandbox@,
            0 < first.len(),
            remaining_captured@ == first.take(remaining_captured@.len() as int),
            remaining_captured@.len() <= first.len(),
            hash_set_inv(&pending),
            obeys_deep_eq::<SealedRosterKey>(),
            obeys_key_model::<SealedRosterKey>(),
            pending.deep_view() == sealed_roster_values(first).skip(remaining_captured@.len() as int).to_set(),
            sealed_roster_values(first).skip(remaining_captured@.len() as int).no_duplicates(),
        decreases remaining_captured@.len(),
    ))]
    while !remaining_captured.is_empty() {
        let target = remaining_captured.pop().unwrap();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior_target = target; }
        let key = credential_roster_key!(target);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost i = remaining_captured@.len() as int; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost all = sealed_roster_values(first); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost viewed = key.deep_view(); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let head = seq![all[i]];
            let tail = all.skip(i + 1);
            assert(all.skip(i) =~= head + tail);
            vstd::seq_lib::seq_to_set_distributes_over_add(head, tail);
            assert(head.to_set() =~= Set::empty().insert(all[i]));
            assert(all.skip(i).to_set() =~= tail.to_set().insert(all[i]));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            if all.skip(i + 1).no_duplicates() && !all.skip(i + 1).contains(all[i]) {
                assert forall |j: int,k: int| 0 <= j < k < all.skip(i).len()
                    implies #[trigger] all.skip(i)[j] != #[trigger] all.skip(i)[k] by {
                    if j == 0 {
                        assert(all.skip(i + 1)[k - 1] == all.skip(i)[k]);
                    } else {
                        assert(all.skip(i + 1)[j - 1] == all.skip(i)[j]);
                        assert(all.skip(i + 1)[k - 1] == all.skip(i)[k]);
                    }
                }
            }
            if all.skip(i + 1).contains(all[i]) {
                let j = choose |j: int| 0 <= j < all.skip(i + 1).len() && #[trigger] all.skip(i + 1)[j] == all[i];
                assert(all[i + 1 + j] == all[i]);
            }
            assert(first[i] == prior_target);
            assert(all[i] == viewed);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = pending.deep_view(); }
        let inserted = pending.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(inserted == !before.contains(viewed)); }
        if !inserted {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(before == all.skip(i + 1).to_set());
                assert(all.skip(i + 1).contains(viewed));
                assert(!all.no_duplicates());
                assert(!sealed_credential_target_roster(first, wanted));
            }
            return false;
        }
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(sealed_roster_values(first).skip(0) =~= sealed_roster_values(first));
        assert(sealed_roster_values(first).to_set().difference(Set::empty()) =~= sealed_roster_values(first).to_set());
    }
    let mut seen: HashSet<SealedRosterKey> = HashSet::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            first == captured@,
            wanted == expected@,
            owner@ == expected_owner@,
            sandbox@ == expected_sandbox@,
            0 < first.len(),
            remaining_expected@ == wanted.take(remaining_expected@.len() as int),
            remaining_expected@.len() <= wanted.len(),
            hash_set_inv(&pending),
            obeys_deep_eq::<SealedRosterKey>(),
            obeys_key_model::<SealedRosterKey>(),
            hash_set_inv(&seen),
            sealed_roster_values(first).no_duplicates(),
            seen.deep_view() == sealed_roster_values(wanted).skip(remaining_expected@.len() as int).to_set(),
            seen.deep_view().subset_of(sealed_roster_values(first).to_set()),
            pending.deep_view() == sealed_roster_values(first).to_set().difference(seen.deep_view()),
        decreases remaining_expected@.len(),
    ))]
    while !remaining_expected.is_empty() {
        let target = remaining_expected.pop().unwrap();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost prior_target = target; }
        let key = credential_roster_key!(target);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost i = remaining_expected@.len() as int; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost all = sealed_roster_values(wanted); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost viewed = key.deep_view(); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = seen.deep_view(); }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let head = seq![all[i]];
            let tail = all.skip(i + 1);
            assert(all.skip(i) =~= head + tail);
            vstd::seq_lib::seq_to_set_distributes_over_add(head, tail);
            assert(head.to_set() =~= Set::empty().insert(all[i]));
            assert(all.skip(i).to_set() =~= tail.to_set().insert(all[i]));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(wanted[i] == prior_target);
            assert(all[i] == viewed);
        }
        let already = seen.contains(&key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(already == previous.contains(viewed)); }
        if !already {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost before = pending.deep_view(); }
            let removed = pending.remove(&key);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(removed == before.contains(viewed)); }
            if !removed {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(all.to_set().contains(viewed));
                    assert(!sealed_roster_values(first).to_set().contains(viewed));
                    assert(sealed_roster_values(first).to_set() != all.to_set());
                    assert(!sealed_credential_target_roster(first, wanted));
                }
                return false;
            }
            seen.insert(key);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(pending.deep_view() =~= sealed_roster_values(first).to_set().difference(seen.deep_view()));
                assert(seen.deep_view().subset_of(sealed_roster_values(first).to_set()));
            }
        } else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(previous.insert(viewed) =~= previous); }
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(sealed_roster_values(wanted).skip(0) =~= sealed_roster_values(wanted));
        let stored = sealed_roster_values(first).to_set();
        let required = sealed_roster_values(wanted).to_set();
        assert(pending.deep_view() == stored.difference(required));
        assert(required.subset_of(stored));
        if pending.deep_view().is_empty() {
            assert(stored.subset_of(required));
            assert(stored =~= required);
        } else if stored == required {
            assert(pending.deep_view() =~= Set::empty());
        }
        assert(pending@.is_empty() <==> pending.deep_view().is_empty()) by {
            if !pending@.is_empty() {
                let entry = choose |entry: SealedRosterKey| #[trigger] pending@.contains(entry);
                assert(pending.deep_view().contains(entry.deep_view()));
            } else if !pending.deep_view().is_empty() {
                let id = choose |id| #[trigger] pending.deep_view().contains(id);
                let entry = choose |entry: SealedRosterKey|
                    pending@.contains(entry) && #[trigger] entry.deep_view() == id;
                assert(pending@.contains(entry));
            }
        }
    }
    pending.is_empty()
}

// Rule — A connection is 1–128 UTF-8 bytes without Unicode whitespace. Any connection or grant requires sealed issuance, and a grant time is positive.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_credential_entry_rule(connection, grant_time, issuance, result)))]
pub fn sealed_credential_entry(
    connection: Option<&str>,
    grant_time: Option<u64>,
    issuance: bool,
) -> bool {
    let connection_valid = match connection {
        None => true,
        Some(reference) => {
            let bytes = reference.as_bytes().len();
            bytes > 0
                && bytes <= 128
                && !reference.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(whitespace: bool => ensures whitespace == scalar.is_whitespace()))]
                    |scalar: char| scalar.is_whitespace(),
                )
        }
    };
    connection_valid
        && match grant_time {
            Some(time) => time > 0,
            None => true,
        }
        && (issuance || (connection.is_none() && grant_time.is_none()))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SealedIssuanceTarget<'a> {
    Key(&'a str),
    Mint {
        operation: &'a str,
        provider: &'a str,
        digest: &'a str,
    },
}

// Rule — Return the target's exact provider for a positive signed generation. A Mint must retain its recorded operation and request digest.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures sealed_issuance_provider_rule(target, issuance_operation, issuance_digest, generation, selected)))]
pub fn sealed_issuance_provider<'a>(
    target: SealedIssuanceTarget<'a>,
    issuance_operation: &str,
    issuance_digest: &str,
    generation: u64,
) -> Option<&'a str> {
    if generation == 0 || generation > i64::MAX as u64 {
        return None;
    }
    match target {
        SealedIssuanceTarget::Key(provider) => Some(provider),
        SealedIssuanceTarget::Mint {
            operation,
            provider,
            digest,
        } => {
            if operation == issuance_operation && digest == issuance_digest {
                Some(provider)
            } else {
                None
            }
        }
    }
}

// Rule — A prepared Home may record settlement only when released and with no uncleared native cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_home_released_rule(released, cleanup, result)))]
pub fn prepared_home_released(released: bool, cleanup: Option<bool>) -> bool {
    released && matches!(cleanup, None | Some(true))
}

// Rule — The original slot release remains valid across a newer operation only if its fence precedes the new admission, and an unchanged operation must retain the exact admission fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_release_lineage_rule(same_operation, released, admitted, current, result)))]
pub fn slot_release_lineage(
    same_operation: bool,
    released: u64,
    admitted: u64,
    current: u64,
) -> bool {
    admitted <= current
        && if same_operation {
            released == admitted
        } else {
            released < admitted
        }
}

// Rule — A migrated mint is payable only when it is exact, has no additional key debt and is not unobserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migrated_mint_payable_rule(mint, keys, unobserved, result)))]
pub fn migrated_mint_payable(mint: bool, keys: usize, unobserved: bool) -> bool {
    mint && keys == 0 && !unobserved
}

// Rule — A skipped reservation fence is within the half-open range from the first skipped fence to retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_reservation_fence_rule(first, retire, reference, result)))]
pub fn retirement_reservation_fence(first: u64, retire: u64, reference: u64) -> bool {
    first <= reference && reference < retire
}

// Rule — A failed dispatched Home settlement must prove the exact original Sandbox, operation, fence and both durable markers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failed_home_dispatch_rule(sandbox, op, fence, marker, single_send, result)))]
pub fn failed_home_dispatch(
    sandbox: bool,
    op: bool,
    fence: bool,
    marker: bool,
    single_send: bool,
) -> bool {
    sandbox && op && fence && marker && single_send
}
