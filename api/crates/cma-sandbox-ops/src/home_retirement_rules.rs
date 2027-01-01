//! Match Home retirement cleanup against the retained original authority.
use cma_runtime_wire::agent_sandbox::model::dns_label;

use crate::outbox_claim_metadata::outbox_identity_text_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_retirement_rules_spec.rs");

// Rule — An existing claim keeps its name and UID; any recorded allocation name must match the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_claim_matches_rule(original_name, original_uid, original_member, name, uid, member, result)))]
pub fn cleanup_claim_matches(
    original_name: &str,
    original_uid: &str,
    original_member: Option<&str>,
    name: &str,
    uid: &str,
    member: Option<&str>,
) -> bool {
    original_name == name
        && original_uid == uid
        && (original_member.is_none() || original_member == member)
}

// Rule — An existing member keeps its UID; any recorded PVC UID must match the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_matches_rule(original_uid, original_pvc, uid, pvc, result)))]
pub fn cleanup_member_matches(
    original_uid: &str,
    original_pvc: Option<&str>,
    uid: &str,
    pvc: Option<&str>,
) -> bool {
    original_uid == uid && (original_pvc.is_none() || original_pvc == pvc)
}

// Rule — An absent original Claim imposes no restriction. A recorded Claim requires the same identity and preserves its known member name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_claim_retained_rule(original, observed, result)))]
pub fn cleanup_claim_retained(
    original: Option<(&str, &str, Option<&str>)>,
    observed: Option<(&str, &str, Option<&str>)>,
) -> bool {
    match (original, observed) {
        (None, _) => true,
        (Some((name, uid, member)), Some((observed_name, observed_uid, observed_member))) => {
            cleanup_claim_matches(
                name,
                uid,
                member,
                observed_name,
                observed_uid,
                observed_member,
            )
        }
        (Some(_), None) => false,
    }
}

// Rule — Each original member needs an observed member with the same name, UID and any recorded PVC UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_members_retained_rule(original, observed, result)))]
pub fn cleanup_members_retained(
    original: &[(&str, &str, Option<&str>)],
    observed: &[(&str, &str, Option<&str>)],
) -> bool {
    let mut original_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant original_index <= original.len(),
            forall|index: int| 0 <= index < original_index ==>
                cleanup_member_present(#[trigger] original@[index], observed@),
        decreases original.len() - original_index,
    ))]
    while original_index < original.len() {
        let member = original[original_index];
        if !cleanup_member_present_in(member, observed) {
            return false;
        }
        original_index += 1;
    }
    true
}

// Rule — Find the complete original member in any position of the observed cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_present_rule(member, observed, result)))]
pub fn cleanup_member_present_in(
    member: (&str, &str, Option<&str>),
    observed: &[(&str, &str, Option<&str>)],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|prior: int| 0 <= prior < index ==>
                !cleanup_member_extends(member, #[trigger] observed@[prior]),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let candidate = observed[index];
        if member.0 == candidate.0
            && cleanup_member_matches(member.1, member.2, candidate.1, candidate.2)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(cleanup_member_extends(member, observed@[index as int]));
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Multiple release targets or a dispatched allocation must retain grouped finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grouped_home_release_rule(count, dispatched, result)))]
pub fn grouped_home_release(count: usize, dispatched: bool) -> bool {
    count > 1 || dispatched
}

// Rule — Historical Claim records share their exact name and UID, and their member names agree whenever both are recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_claims_agree_rule(left, right, result)))]
pub fn recorded_claims_agree(
    left: (&str, &str, Option<&str>),
    right: (&str, &str, Option<&str>),
) -> bool {
    cleanup_claim_matches(left.0, left.1, left.2, right.0, right.1, right.2)
        || cleanup_claim_matches(right.0, right.1, right.2, left.0, left.1, left.2)
}

// Rule — Every cleanup row named by the original Home receipt shares its member UID and any observed PVC UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_home_members_rule(receipt, observed, result)))]
pub fn historical_home_members_agree(
    receipt: (Option<&str>, &str, &str),
    observed: &[(&str, &str, Option<&str>)],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|prior: int| 0 <= prior < index ==>
                historical_home_member_agrees(receipt, #[trigger] observed@[prior]),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let member = observed[index];
        if Some(member.0) == receipt.0
            && !cleanup_member_matches(member.1, member.2, receipt.1, Some(receipt.2))
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Check a stored generation only for the original member, using the receipt's exact generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_home_generation_rule(receipt, runtime, present, result)))]
pub fn historical_home_generation_target(
    receipt: (Option<&str>, &str, u64),
    runtime: (&str, Option<&str>),
    present: bool,
) -> Option<u64> {
    if present
        && receipt.0 == Some(runtime.0)
        && (runtime.1.is_none() || runtime.1 == Some(receipt.1))
    {
        Some(receipt.2)
    } else {
        None
    }
}

// Rule — Use the primary Claim's member when the primary Claim exists. Consult cleanup only if it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_storage_member_rule(primary, cleanup, result)))]
pub fn historical_storage_member<'a>(
    primary: Option<Option<&'a str>>,
    cleanup: Option<Option<&'a str>>,
) -> Option<&'a str> {
    match primary {
        Some(member) => member,
        None => match cleanup {
            Some(member) => member,
            None => None,
        },
    }
}

// Rule — If both values are present, the historical storage reference must be exactly "home-" followed by the selected member name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_storage_reference_rule(storage, member, result)))]
pub fn historical_storage_reference_matches(storage: Option<&[u8]>, member: Option<&[u8]>) -> bool {
    let (Some(reference), Some(name)) = (storage, member) else {
        return true;
    };
    let prefix: &[u8] = &[b'h', b'o', b'm', b'e', b'-'];
    if reference.len() < prefix.len() || reference.len() - prefix.len() != name.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant storage == Some(reference), member == Some(name),
            index <= reference.len(), prefix@ == historical_storage_prefix(),
            reference.len() >= prefix.len(), reference.len() - prefix.len() == name.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] reference@[i] == (prefix@ + name@)[i],
        decreases reference.len() - index,
    ))]
    while index < reference.len() {
        let expected = if index < prefix.len() {
            prefix[index]
        } else {
            name[index - prefix.len()]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(expected == (prefix@ + name@)[index as int]);
        }
        if reference[index] != expected {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(reference@[index as int] != (prefix@ + name@)[index as int]);
                assert(reference@ != prefix@ + name@);
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(reference@ =~= prefix@ + name@);
    }
    true
}

// Rule — A first identity observation is retained. A later observation must match the existing value exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_home_identity_rule(expected, current, result)))]
pub fn historical_home_identity<'a>(expected: Option<&str>, current: &'a str) -> Option<&'a str> {
    if expected.is_none() || expected == Some(current) {
        Some(current)
    } else {
        None
    }
}

// Rule — An explicit historical Home reference requires the same stored storage reference on a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures explicit_historical_home_reference_rule(reference, receipt_storage, result)))]
pub fn explicit_historical_home_reference_matches(
    reference: &str,
    receipt_storage: Option<&str>,
) -> bool {
    receipt_storage == Some(reference)
}

// Rule — A native Claim keeps valid name and UID labels, a nonblank control-free version, and a valid member label when recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_claim_coordinates_rule(name, uid, version, member, result)))]
pub fn native_home_claim_coordinates(
    name: &str,
    uid: &str,
    version: &str,
    member: Option<&str>,
) -> bool {
    dns_label(name)
        && dns_label(uid)
        && outbox_identity_text_valid(version)
        && match member {
            Some(member) => dns_label(member),
            None => true,
        }
}

// Rule — An attached native Home records a valid member UID and PVC UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_attachment_coordinates_rule(member_uid, pvc_uid, result)))]
pub fn native_home_attachment_coordinates(member_uid: &str, pvc_uid: &str) -> bool {
    dns_label(member_uid) && dns_label(pvc_uid)
}

// Rule — A canary admits only a selected canary pool with the exact requested image. Ordinary requests accept any pool selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_pool_matches_rule(canary, result)))]
pub fn canary_pool_matches(canary: Option<Option<(bool, bool)>>) -> bool {
    match canary {
        None => true,
        Some(Some((cold_canary, image_matches))) => cold_canary && image_matches,
        Some(None) => false,
    }
}

// Rule — Cleanup may run only after the exact newly planned cleanup has already been committed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_plan_committed_rule(retained_matches, result)))]
pub fn cleanup_plan_committed(retained_matches: Option<bool>) -> bool {
    matches!(retained_matches, Some(true))
}
