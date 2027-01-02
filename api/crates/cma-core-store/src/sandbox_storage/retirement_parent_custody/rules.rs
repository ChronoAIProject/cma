//! Retained parent and debt custody while a native retirement action is admitted.

use cma_types::operation_keys::CompensationDebtKind;
use std::collections::HashSet;
#[cfg(verus_keep_ghost)]
use vstd::std_specs::hash::{hash_set_inv, lemma_hash_set_insert_ensures_if_obeys_deep_eq};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The credential evidence a settlement may clear, beside the evidence it retains.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CredentialCustody<R, A, D> {
    pub retained: R,
    pub delivered: bool,
    pub current: Option<A>,
    pub pending: Option<A>,
    pub revoke_debt: Vec<D>,
}

/// Rule — Settlement clears both key authorities, delivery and revoke debt. All other evidence stays.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_credential_rule(credential, settled)))]
pub fn settled_credential<R, A, D>(
    credential: CredentialCustody<R, A, D>,
) -> CredentialCustody<R, A, D> {
    CredentialCustody {
        retained: credential.retained,
        delivered: false,
        current: None,
        pending: None,
        revoke_debt: Vec::new(),
    }
}

/// Rule — The next credential is the current one, or exactly the settled form of the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(preserved =>
    requires credential_answers(current, next, settle, equal),
    ensures credential_custody_rule(current, next, settle, equal, preserved)
))]
pub fn credential_custody<C, S: FnOnce(&C) -> C, F: Fn(&C, &C) -> bool>(
    current: &C,
    next: &C,
    settle: S,
    equal: F,
) -> bool {
    if equal(current, next) {
        return true;
    }
    let settled = settle(current);
    equal(next, &settled)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedCustody;

/// Rule — Without an action every parent passes. An action must match both parents, and the save must retain the lifecycle and the credential custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires parent_answers(action, current, next, matches, same_lifecycle, keeps_credential),
    ensures parent_custody_rule(action, current, next, matches, same_lifecycle, keeps_credential, result)
))]
pub fn parent_custody<A, P, M, L, C>(
    action: Option<&A>,
    current: &P,
    next: &P,
    matches: M,
    same_lifecycle: L,
    keeps_credential: C,
) -> Result<(), ChangedCustody>
where
    M: Fn(&A, &P) -> bool,
    L: Fn(&P, &P) -> bool,
    C: Fn(&P, &P) -> bool,
{
    let Some(action) = action else {
        return Ok(());
    };
    if matches(action, current)
        && matches(action, next)
        && same_lifecycle(current, next)
        && keeps_credential(current, next)
    {
        Ok(())
    } else {
        Err(ChangedCustody)
    }
}

// Rule — A retained Home is covered when the first matching historical payload is found anywhere in the original list.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires home_history_answers(payloads, target, covers),
    ensures home_history_coverage_rule(payloads, target, covers, covered),
))]
pub fn home_history_covers<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    payloads: &'a [P],
    target: &'a T,
    covers: F,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= payloads.len(),
            home_history_answers(payloads, target, covers),
            forall |past: int| 0 <= past < index
                ==> !(#[trigger] home_payload_matches(payloads, target, covers, past)),
        decreases payloads.len() - index,
    ))]
    while index < payloads.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(crate::rules::answers_one_result_for(covers, &payloads@[index as int], target));
        }
        let covered = covers(&payloads[index], target);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(covered == home_payload_matches(payloads, target, covers, index as int));
        }
        if covered {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — A Home release is due only when no legacy record, historical payload, or earlier queued target covers it.
#[cfg_attr(verus_keep_ghost, verus_spec(pending =>
    requires home_release_answers(prior_home, history, target, unpaid, covers, same_target),
    ensures home_release_pending_rule(prior_home, history, target, unpaid, covers, same_target, pending),
))]
pub fn home_release_pending<'a, P, T, C, E>(
    prior_home: bool,
    history: &'a [P],
    target: &'a T,
    unpaid: &'a [T],
    covers: C,
    same_target: E,
) -> bool
where
    C: Fn(&'a P, &'a T) -> bool,
    E: Fn(&'a T, &'a T) -> bool,
{
    !prior_home
        && !home_history_covers(history, target, covers)
        && !home_history_covers(unpaid, target, same_target)
}

/// One reference in an expected debt group.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementDebtReference<'a> {
    pub key: &'a str,
    pub kind: CompensationDebtKind,
    pub origin_fence: u64,
}

/// The original no-effect identifier or all of the group's retained debt references.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementDebtExpectation<'a> {
    NoEffect {
        observed: &'a str,
        expected: &'a str,
    },
    Debts {
        references: &'a [RetirementDebtReference<'a>],
        kind: CompensationDebtKind,
        admitted_key: &'a str,
        admitted_fence: u64,
    },
}

// Rule — A retirement group carries the exact no-effect identifier or a nonempty list of distinct references of its kind with the admitted key on its original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == retirement_debt_expectation_rule(expectation),
))]
pub fn retirement_debt_expectation_valid(expectation: RetirementDebtExpectation<'_>) -> bool {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup};

    let (references, kind, admitted_key, admitted_fence) = match expectation {
        RetirementDebtExpectation::NoEffect { observed, expected } => return observed == expected,
        RetirementDebtExpectation::Debts { references, kind, admitted_key, admitted_fence } => {
            (references, kind, admitted_key, admitted_fence)
        }
    };
    if references.is_empty() {
        return false;
    }

    let mut seen = HashSet::<String>::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= references.len(), !references.is_empty(),
            expectation == (RetirementDebtExpectation::Debts { references, kind, admitted_key, admitted_fence }),
            hash_set_inv(&seen),
            forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                <==> exists |i: int| 0 <= i < index && (#[trigger] references@[i]).key@ == key,
            forall |i: int| 0 <= i < index
                ==> retirement_debt_reference_valid(#[trigger] references@[i], kind, admitted_key, admitted_fence),
            forall |i: int, j: int| #![trigger references@[i], references@[j]]
                0 <= i < j < index ==> references@[i].key@ != references@[j].key@,
        decreases references.len() - index,
    ))]
    while index < references.len() {
        let reference = references[index];
        let same_kind = matches!(
            (reference.kind, kind),
            (CredentialRevoke, CredentialRevoke)
                | (ChannelUnbind, ChannelUnbind)
                | (HomeStorageRelease, HomeStorageRelease)
                | (PoolClaimCleanup, PoolClaimCleanup)
        );
        if !same_kind || (reference.key == admitted_key && reference.origin_fence != admitted_fence) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!retirement_debt_reference_valid(references@[index as int], kind, admitted_key, admitted_fence));
            }
            return false;
        }
        let key = reference.key.to_owned();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = seen;
            let ghost previous_keys = seen.deep_view();
            let ghost key_before_insert = key;
        }
        let inserted = seen.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(vstd::laws_eq::obeys_deep_eq::<String>()) by {
                reveal(vstd::laws_eq::obeys_deep_eq);
            }
            lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &seen, key_before_insert, inserted);
        }
        if !inserted {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous_keys.contains(reference.key@));
                let earlier = choose |i: int| 0 <= i < index
                    && (#[trigger] references@[i]).key@ == reference.key@;
                assert(references@[earlier].key@ == references@[index as int].key@);
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                == (exists |i: int| 0 <= i <= index && (#[trigger] references@[i]).key@ == key) by {
                if key == reference.key@ {
                    assert(references@[index as int].key@ == key);
                } else if seen.deep_view().contains(key) {
                    assert(previous_keys.contains(key));
                } else if exists |i: int| 0 <= i <= index && (#[trigger] references@[i]).key@ == key {
                    let i = choose |i: int| 0 <= i <= index && (#[trigger] references@[i]).key@ == key;
                    assert(i < index);
                    assert(previous_keys.contains(key));
                }
            }
            assert forall |i: int, j: int| 0 <= i < j <= index
                implies references@[i].key@ != references@[j].key@ by {
                if j == index && references@[i].key@ == reference.key@ {
                    assert(previous_keys.contains(reference.key@));
                }
            }
        }
        index += 1;
    }
    true
}

// Rule — Validate every retirement debt group in the fixed credential, channel and Home order, stopping on the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires retirement_debt_groups_answers(credential, channel, home, validate),
    ensures valid == retirement_debt_groups_rule(credential, channel, home, validate),
))]
pub fn retirement_debt_groups_valid<'a, G, F: Fn(&'a G, CompensationDebtKind) -> bool>(
    credential: &'a G,
    channel: &'a G,
    home: &'a G,
    validate: F,
) -> bool {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    validate(credential, CredentialRevoke)
        && validate(channel, ChannelUnbind)
        && validate(home, HomeStorageRelease)
}

// Rule — Provisioning allows the original Home dispatch without history, and a failed parent needs a matching historical payload.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires dispatched_home_history_answers(status, history, target, covers),
    ensures dispatched_home_history_rule(status, history, target, covers, allowed),
))]
pub fn dispatched_home_history_allows_release<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    status: Option<&str>,
    history: &'a [P],
    target: &'a T,
    covers: F,
) -> bool {
    let Some(status) = status else {
        return false;
    };
    status == "provisioning"
        || (status == "failed" && home_history_covers(history, target, covers))
}
