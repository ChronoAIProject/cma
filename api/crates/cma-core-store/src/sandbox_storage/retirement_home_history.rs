//! Select the original Home release evidence and preserve its custody.

use cma_sandbox_domain::lease::MajorOpKind;
use cma_types::operation_keys::CompensationDebtKind;
use layer3_adapter::agent_sandbox::NativePoolMember;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_home_history_spec.rs");

/// Rule — Combine only an attachment with native origin and its retained cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(combined => ensures retirement_combined_home_rule(attachment, cleanup, combined)))]
pub fn retirement_combined_home<A, C>(
    attachment: Option<(A, bool)>,
    cleanup: Option<C>,
) -> Option<(A, C)> {
    match (attachment, cleanup) {
        (Some((attachment, true)), Some(cleanup)) => Some((attachment, cleanup)),
        _ => None,
    }
}

/// Rule — A native receipt requires the original member name and UID.
/// A legacy receipt uses its original storage reference and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures retirement_confirmed_home_identity_rule(native, storage, identity)))]
pub fn retirement_confirmed_home_identity<'a>(
    native: Option<(Option<&'a str>, &'a str)>,
    storage: (&'a str, &'a str),
) -> Option<(&'a str, &'a str)> {
    match native {
        Some((Some(name), uid)) => Some((name, uid)),
        Some((None, _)) => None,
        None => Some(storage),
    }
}

/// Rule — A runtime identity comes only from the retained native member name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures retirement_native_runtime_identity_rule(native, identity)))]
pub fn retirement_native_runtime_identity<'a>(
    native: Option<(Option<&'a str>, &'a str)>,
) -> Option<(&'a str, &'a str)> {
    match native {
        Some((Some(name), uid)) => Some((name, uid)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementHomeReservation<C, R> {
    Retained(C),
    Unconfirmed(R),
    Absent,
}

/// Rule — Keep stored cleanup. Use the reservation only when there is no receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_home_reservation_rule(receipt_present, retained, reservation, plan)))]
pub fn retirement_home_reservation<C, R>(
    receipt_present: bool,
    retained: Option<C>,
    reservation: R,
) -> RetirementHomeReservation<C, R> {
    match retained {
        Some(cleanup) => RetirementHomeReservation::Retained(cleanup),
        None if !receipt_present => RetirementHomeReservation::Unconfirmed(reservation),
        None => RetirementHomeReservation::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementLegacyHome<C, R> {
    Dispatched,
    Confirmed(C),
    Reservation(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementHomePayload<G, C, R> {
    Grouped(G),
    Confirmed(C),
    Reservation(R),
    NoLegacyForm,
}

/// Rule — A present grouped field owns the decision, even if its BSON cannot decode.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_home_payload_source_rule(grouped, legacy, source)))]
pub fn retirement_home_payload_source<G, C, R>(
    grouped: Option<G>,
    legacy: RetirementLegacyHome<C, R>,
) -> RetirementHomePayload<G, C, R> {
    if let Some(grouped) = grouped {
        return RetirementHomePayload::Grouped(grouped);
    }
    match legacy {
        RetirementLegacyHome::Dispatched => RetirementHomePayload::NoLegacyForm,
        RetirementLegacyHome::Confirmed(home) => RetirementHomePayload::Confirmed(home),
        RetirementLegacyHome::Reservation(home) => RetirementHomePayload::Reservation(home),
    }
}

/// Rule — Keep a retained Claim only when its name, UID and any recorded
/// assignment agree with the receipt. An absent assignment can be filled in.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_cleanup_claim_rule(name, uid, assigned, expected_name, expected_uid, expected_assigned, matches)))]
pub fn retirement_cleanup_claim(
    name: &str,
    uid: &str,
    assigned: Option<&str>,
    expected_name: &str,
    expected_uid: &str,
    expected_assigned: Option<&str>,
) -> bool {
    if name != expected_name || uid != expected_uid {
        return false;
    }
    retirement_optional_home_identity(assigned, expected_assigned)
}

/// Rule — The selected member must have the original UID and any stored PVC
/// UID must agree with the receipt. An absent PVC UID can be filled in.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_cleanup_member_rule(uid, pvc, expected_uid, expected_pvc, matches)))]
pub fn retirement_cleanup_member(
    uid: &str,
    pvc: Option<&str>,
    expected_uid: &str,
    expected_pvc: Option<&str>,
) -> bool {
    uid == expected_uid && retirement_optional_home_identity(pvc, expected_pvc)
}

/// Rule — Compare the first retained member with the same exact name.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retirement_cleanup_member_index_rule(members, name, found)))]
pub fn retirement_cleanup_member_index(members: &[NativePoolMember], name: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= members.len(),
            forall |earlier: int| 0 <= earlier < index
                ==> !(#[trigger] member_has_name(members, earlier, name)),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        if members[index].name.as_str() == name {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Rule — An already recorded optional identity must match the original value.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_optional_home_identity_rule(stored, expected, matches)))]
pub fn retirement_optional_home_identity(stored: Option<&str>, expected: Option<&str>) -> bool {
    match (stored, expected) {
        (None, _) => true,
        (Some(stored), Some(expected)) => stored == expected,
        (Some(_), None) => false,
    }
}

/// Rule — Prior credential coverage requires at most one generation and the
/// original exact-target or migrated-key route.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures retirement_historical_credential_rule(generation, generation_count, targets, migrated_key, covered)))]
pub fn retirement_historical_credential(
    generation: Option<u64>,
    generation_count: usize,
    targets: usize,
    migrated_key: bool,
) -> bool {
    generation_count <= 1
        && ((generation.is_none() && targets == 1) || (targets == 0 && migrated_key))
}

/// Rule — Only an exact provider key target contributes to that key's retained history.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_historical_credential_key_rule(stored, key, matches)))]
pub fn retirement_historical_credential_key(stored: Option<&str>, key: &str) -> bool {
    matches!(stored, Some(stored) if stored == key)
}

/// Rule — The retained reservation covers only its original generation and
/// its original in-flight operation.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures retirement_provision_covered_rule(reservation, operation, cleanup_generation, covered)))]
pub fn retirement_provision_covered(
    reservation: Option<(u64, &str)>,
    operation: Option<&str>,
    cleanup_generation: u64,
) -> bool {
    match (reservation, operation) {
        (Some((generation, original_op)), Some(op)) => {
            generation == cleanup_generation && op == original_op
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementHomeSource<H, S> {
    Current(H),
    Superseded(S),
    Detached(H),
}

/// Rule — Visit the current Home, superseded Homes in their stored order, and
/// the detached Home. Borrow the selected row without consuming later Homes.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_home_at_rule(current, superseded, detached, index, source)))]
pub fn retirement_home_at<'a, H, S>(
    current: Option<&'a H>,
    superseded: &'a [S],
    detached: Option<&'a H>,
    index: usize,
) -> Option<RetirementHomeSource<&'a H, &'a S>> {
    let position = match current {
        Some(home) if index == 0 => return Some(RetirementHomeSource::Current(home)),
        Some(_) => index - 1,
        None => index,
    };
    if position < superseded.len() {
        return Some(RetirementHomeSource::Superseded(&superseded[position]));
    }
    if position == superseded.len() {
        if let Some(home) = detached {
            return Some(RetirementHomeSource::Detached(home));
        }
    }
    None
}

/// Rule — Skip a released Home. A matching detached fallback supersedes only
/// a Home with neither receipt nor native reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(inspect => ensures retirement_inspect_home_rule(released, receipt_present, pool_present, same_detached_request, inspect)))]
pub fn retirement_inspect_home(
    released: bool,
    receipt_present: bool,
    pool_present: bool,
    same_detached_request: bool,
) -> bool {
    !released && (receipt_present || pool_present || !same_detached_request)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementHomeDispatch {
    KeepTargets,
    ReadCurrentDispatch,
    UncoveredHome,
}

/// Rule — Only the current Home can use the stored dispatch, and only when
/// there is neither a concrete target nor an exact legacy Home record.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_home_dispatch_rule(prior_home, target_count, current_home, plan)))]
pub fn retirement_home_dispatch(
    prior_home: bool,
    target_count: usize,
    current_home: bool,
) -> RetirementHomeDispatch {
    if prior_home || target_count != 0 {
        RetirementHomeDispatch::KeepTargets
    } else if current_home {
        RetirementHomeDispatch::ReadCurrentDispatch
    } else {
        RetirementHomeDispatch::UncoveredHome
    }
}

/// Rule — Read the original Create dispatch only for a provisioning or failed
/// parent whose stored lease belongs to ProvisionSandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_dispatch_lease_rule(status, kind, allowed)))]
pub fn retirement_dispatch_lease(status: Option<&str>, kind: MajorOpKind) -> bool {
    let allowed_status = match status {
        Some(status) => status == "provisioning" || status == "failed",
        None => false,
    };
    allowed_status && matches!(kind, MajorOpKind::ProvisionSandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementHistoryRecord {
    Home,
    CredentialTargets,
    MigratedCredential,
    Ignore,
}

/// Rule — Home debts preserve their payload. Only credential debts distinguish
/// owner-tagged targets from migrated credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_history_record_rule(kind, owner_tag_present, route)))]
pub fn retirement_history_record(
    kind: CompensationDebtKind,
    owner_tag_present: bool,
) -> RetirementHistoryRecord {
    match kind {
        CompensationDebtKind::HomeStorageRelease => RetirementHistoryRecord::Home,
        CompensationDebtKind::CredentialRevoke if owner_tag_present => {
            RetirementHistoryRecord::CredentialTargets
        }
        CompensationDebtKind::CredentialRevoke => RetirementHistoryRecord::MigratedCredential,
        CompensationDebtKind::ChannelUnbind | CompensationDebtKind::PoolClaimCleanup => {
            RetirementHistoryRecord::Ignore
        }
    }
}

/// Rule — An original migrated debt supplies its keys and adds the observed
/// mint evidence. Other migrated debt rows keep the original evidence flags.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures retirement_migrated_credential_history_rule(original_release, unobserved, mint_present, prior, state)))]
pub fn retirement_migrated_credential_history(
    original_release: bool,
    unobserved: bool,
    mint_present: bool,
    prior: (bool, bool),
) -> Option<(bool, bool)> {
    if original_release {
        Some((prior.0 || unobserved, prior.1 || unobserved || mint_present))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementDetachedDispatch {
    Refused,
    ReadFence,
    ReadAllocation,
}

/// Rule — Qualify the original adopted operation before reading its fence,
/// and the matching fence before reading the allocation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_detached_dispatch_rule(operation, original, fence, origin, step)))]
pub fn retirement_detached_dispatch(
    operation: Option<&str>,
    original: &str,
    fence: Option<u64>,
    origin: u64,
) -> RetirementDetachedDispatch {
    if !matches!(operation, Some(operation) if operation == original) {
        return RetirementDetachedDispatch::Refused;
    }
    match fence {
        None => RetirementDetachedDispatch::ReadFence,
        Some(fence) if fence == origin => RetirementDetachedDispatch::ReadAllocation,
        Some(_) => RetirementDetachedDispatch::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementDetachedSource<D> {
    Stored(D),
    AlreadyPublished,
    Missing,
}

/// Rule — Read an actual detached receipt when present. Absence is allowed
/// only after observing the published Home.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_detached_source_rule(stored, published, source)))]
pub fn retirement_detached_source<D>(
    stored: Option<D>,
    published: bool,
) -> RetirementDetachedSource<D> {
    match stored {
        Some(stored) => RetirementDetachedSource::Stored(stored),
        None if published => RetirementDetachedSource::AlreadyPublished,
        None => RetirementDetachedSource::Missing,
    }
}

/// Rule — Bind the receipt Claim name, original generation and pool together.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_adopted_home_request_rule(receipt, original, matches)))]
pub fn retirement_adopted_home_request(
    receipt: (&str, u64, &str),
    original: (&str, u64, &str),
) -> bool {
    receipt.0 == original.0 && receipt.1 == original.1 && receipt.2 == original.2
}

/// Rule — Require an assigned member and preserve any recorded member name.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_adopted_home_member_rule(assigned, original, matches)))]
pub fn retirement_adopted_home_member(assigned: Option<&str>, original: Option<&str>) -> bool {
    match assigned {
        Some(assigned) => {
            !assigned.is_empty() && retirement_optional_home_identity(original, Some(assigned))
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementDetachedIdentity<'a> {
    pub claim_name: &'a str,
    pub claim_uid: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub sandbox_uid: &'a str,
    pub pvc_name: &'a str,
    pub pvc_uid: &'a str,
    pub pool_id: &'a str,
    pub image: &'a str,
}

/// Rule — Match the detached record to the original receipt and adopted pool.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures retirement_detached_identity_rule(stored, original, matches)))]
pub fn retirement_detached_identity(
    stored: RetirementDetachedIdentity<'_>,
    original: RetirementDetachedIdentity<'_>,
) -> bool {
    stored.claim_name == original.claim_name
        && stored.claim_uid == original.claim_uid
        && match (stored.sandbox_name, original.sandbox_name) {
            (Some(stored), Some(original)) => stored == original,
            _ => false,
        }
        && stored.sandbox_uid == original.sandbox_uid
        && stored.pvc_name == original.pvc_name
        && stored.pvc_uid == original.pvc_uid
        && stored.pool_id == original.pool_id
        && stored.image == original.image
}
