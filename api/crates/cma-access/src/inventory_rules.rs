//! Ordering rules for membership inventory observations.
use cma_types::{resource_access::MembershipError, Capability};

use crate::rules::{inventory_subject, provider_has_grant};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_rules_spec.rs");

// Rule — Check the retained pairs in source order and return the first
// refusal unchanged. Success requires coverage of the entire retained list.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires inventory_checks_answer_once(pairs, check),
    ensures ordered_inventory_checks(pairs, check, out)
))]
pub fn require_inventory_pairs<'a, T, E>(
    pairs: &'a [T],
    check: impl Fn(usize, &'a T) -> Result<(), E>,
) -> Result<(), E> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pairs@.len(),
            inventory_checks_answer_once(pairs, check),
            inventory_checks_accepted(pairs, check, index as int),
        decreases pairs@.len() - index,
    ))]
    while index < pairs.len() {
        let result = check(index, &pairs[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(check.ensures((index, &pairs@[index as int]), result));
        }
        match result {
            Ok(_value) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(result == Ok(_value));
                    assert(_value == ());
                    assert(check.ensures((index, &pairs@[index as int]), Ok(())));
                    assert forall |i: usize| i < index + 1 implies
                        #[trigger] check.ensures((i, &pairs@[i as int]), Ok(())) by {
                        if i < index {
                            assert(inventory_checks_accepted(pairs, check, index as int));
                            assert(check.ensures((i, &pairs@[i as int]), Ok(())));
                        }
                    };
                }
            }
            Err(error) => return Err(error),
        }
        index += 1;
    }
    Ok(())
}

// Rule — A supplied organization takes the explicit route. Only a missing
// selector requests provider discovery.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_lookup_source(explicit, out)))]
pub fn inventory_needs_discovery(explicit: Option<&str>) -> bool {
    explicit.is_none()
}

// Rule — Retain only the explicit selector when present. Otherwise retain
// the entire bounded discovered list in its original order. Validate each
// selected subject before permitting the membership reads.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_subjects_result(explicit, discovered@, out)))]
pub fn inventory_subjects<'a>(
    explicit: Option<&'a str>,
    discovered: &[&'a str],
) -> Result<Vec<&'a str>, MembershipError> {
    if let Some(id) = explicit {
        if !inventory_subject(id) {
            return Err(MembershipError::InvalidEvidence);
        }
        let ids = vec![id];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(ids@ =~= seq![id]);
            assert(inventory_subject_result(id, true));
        }
        return Ok(ids);
    }
    if !crate::rules::inventory_fanout(discovered.len()) {
        return Err(MembershipError::Unavailable);
    }

    let mut ids = Vec::with_capacity(discovered.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index == ids@.len() <= discovered@.len(),
            explicit.is_none(),
            discovered@.len() <= 128,
            ids@ =~= discovered@.take(index as int),
            all_inventory_ids_valid(discovered@, index as int),
        decreases discovered@.len() - index
    ))]
    while index < discovered.len() {
        let id = discovered[index];
        if !inventory_subject(id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!inventory_subject_result(discovered@[index as int], true));
                assert(!all_inventory_ids_valid(discovered@, discovered@.len() as int));
                assert(inventory_subjects_result(explicit, discovered@, Err(MembershipError::InvalidEvidence)));
            }
            return Err(MembershipError::InvalidEvidence);
        }
        ids.push(id);
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(index == discovered@.len());
        assert(ids@ =~= discovered@);
    }
    Ok(ids)
}

// Rule — A grant survives the inventory read exactly when it appears in
// every retained provider list, including the empty intersection basis.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    ensures inventory_grant_result(providers@, capability, out)
))]
pub fn inventory_grant(providers: &[Vec<Capability>], capability: Capability) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= providers@.len(),
            inventory_provider_intersection(providers@, index as int, capability),
        decreases providers@.len() - index
    ))]
    while index < providers.len() {
        if !provider_has_grant(&providers[index], capability) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Publication can keep only grants in the request that are present in
// every retained provider, and must keep each such grant.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    ensures inventory_grants_result(requested@, providers@, out@)
))]
pub fn inventory_grants(
    requested: &[Capability],
    providers: &[Vec<Capability>],
) -> Vec<Capability> {
    let mut retained = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= requested@.len(),
            inventory_grants_prefix(requested@.take(index as int), providers@, retained@),
        decreases requested@.len() - index
    ))]
    while index < requested.len() {
        let capability = requested[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = retained@; }
        let allowed = inventory_grant(providers, capability);
        if allowed {
            retained.push(capability);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = requested@.take(index as int);
            let next = requested@.take(index as int + 1);
            assert(next =~= prefix.push(capability));
            assert(retained@ =~= if allowed { previous.push(capability) } else { previous });
            assert forall |item: Capability| #[trigger] retained@.contains(item) <==>
                next.contains(item) && inventory_provider_intersection(providers@, providers@.len() as int, item)
            by {
                assert(previous.contains(item) <==> prefix.contains(item)
                    && inventory_provider_intersection(providers@, providers@.len() as int, item));
                assert(next.contains(item) <==> (prefix.contains(item) || item == capability)) by {
                    vstd::seq_lib::lemma_seq_contains_after_push(prefix, capability, item);
                };
                assert(retained@.contains(item) <==> (previous.contains(item) || (allowed && item == capability))) by {
                    if allowed {
                        vstd::seq_lib::lemma_seq_contains_after_push(previous, capability, item);
                    }
                };
                if item == capability {
                    assert(allowed == inventory_provider_intersection(providers@, providers@.len() as int, item));
                }
            };
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(index == requested@.len());
        assert(requested@.take(index as int) =~= requested@);
    }
    retained
}
