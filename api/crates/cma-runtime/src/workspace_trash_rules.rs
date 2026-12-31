//! Identify the exact trash entry and permit before workspace reclamation.

use crate::enforcement::{bytes_at, exact_bytes};
use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg(verus_keep_ghost)]
include!("workspace_trash_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECLAIM_PREFIX: &str = "~reclaim-";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUTHORIZATION_PREFIX: &str = ".sweep-";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashEntry {
    RecoverSharedMove,
    InspectPermit,
    Hold,
    Ready,
    Historical,
    Isolated,
}

/// Classify a trash entry before any attempt to recover it, rename it or remove it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_entry_rule(name@, legacy, result)))]
pub fn trash_entry(name: &[u8], legacy: bool) -> TrashEntry {
    if bytes_at(name, b".publish-", 0) {
        TrashEntry::RecoverSharedMove
    } else if bytes_at(name, b".sweep-", 0) {
        TrashEntry::InspectPermit
    } else if bytes_at(name, b".", 0) {
        if !legacy || bytes_at(name, b".shared-", 0) {
            TrashEntry::Hold
        } else {
            TrashEntry::Historical
        }
    } else if bytes_at(name, b"~reclaim-", 0) {
        TrashEntry::Isolated
    } else {
        TrashEntry::Ready
    }
}

/// Return the first byte of the identity-bearing portion of a reclaimable entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_entry_name_offset_rule(entry, result)))]
pub fn trash_entry_name_offset(entry: TrashEntry) -> Option<usize> {
    match entry {
        TrashEntry::Ready => Some(0),
        TrashEntry::Historical => Some(1),
        TrashEntry::Isolated => Some(9),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReclaimPermit {
    Retain,
    Refuse,
    AuthorizeThenIsolate,
    Isolate,
    AuthorizeIsolated,
}

/// A saved permit can resume only its exact isolated name. Otherwise establish custody before saving a permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_permit_rule(entry, saved, isolated@, result)))]
pub fn reclaim_permit(entry: TrashEntry, saved: Option<&[u8]>, isolated: &[u8]) -> ReclaimPermit {
    if let Some(saved) = saved {
        return if matches!(entry, TrashEntry::Isolated) && exact_bytes(saved, isolated) {
            ReclaimPermit::Retain
        } else {
            ReclaimPermit::Refuse
        };
    }
    match entry {
        TrashEntry::Ready => ReclaimPermit::AuthorizeThenIsolate,
        TrashEntry::Historical => ReclaimPermit::Isolate,
        TrashEntry::Isolated => ReclaimPermit::AuthorizeIsolated,
        _ => ReclaimPermit::Refuse,
    }
}

/// Authenticate the permit contents against the exact native filename.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures saved_trash_name_rule(saved, name@, result)))]
pub fn saved_trash_name_matches(saved: Option<&[u8]>, name: &[u8]) -> bool {
    match saved {
        Some(saved) => exact_bytes(saved, name),
        None => false,
    }
}

/// A stored permit may only name a single isolated entry beneath the trash root.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolated_trash_name_rule(name@, result)))]
pub fn isolated_trash_name(name: &[u8]) -> bool {
    if !bytes_at(name, b"~reclaim-", 0) {
        return false;
    }
    let mut index = 9;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 9 <= index <= name@.len(), matches_at(name@, b"~reclaim-"@, 0),
            forall |i: int| 9 <= i < index ==> #[trigger] name@[i] != b'/',
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if name[index] == b'/' {
            return false;
        }
        index += 1;
    }
    true
}

/// Match the full permit path before acting on the isolated entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_permit_path_rule(observed@, expected@, result)))]
pub fn trash_permit_path_matches(observed: &[PathPart<'_>], expected: &[PathPart<'_>]) -> bool {
    observed.len() == expected.len()
        && path_components_equal(observed, 0, expected, 0, observed.len())
}

/// Verify the directory and its exact device/inode pair before observing the mount.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_directory_identity_rule(directory, observed, expected, result)))]
pub fn trash_directory_identity(
    directory: bool,
    observed: (u64, u64),
    expected: (u64, u64),
) -> bool {
    directory && observed.0 == expected.0 && observed.1 == expected.1
}

/// Device and inode alone cannot authorize deletion across a mount boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_mount_identity_rule(observed, expected, result)))]
pub fn trash_mount_identity(observed: u64, expected: u64) -> bool {
    observed == expected
}

/// Historical names use a 64-digit digest and accept upper-case hexadecimal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_digest_rule(digest@, result)))]
pub fn trash_digest_valid(digest: &[u8]) -> bool {
    if digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= digest@.len() == 64,
            forall |i: int| 0 <= i < index ==> trash_hex_digit(#[trigger] digest@[i]),
        decreases digest@.len() - index,
    ))]
    while index < digest.len() {
        if !matches!(digest[index], b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashAuthority {
    Qualified,
    ObserveHistorical,
    Refuse,
}

/// An existing qualified receipt wins. A historical source may only be consulted when available.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_authority_rule(qualified, legacy, result)))]
pub fn trash_authority(qualified: bool, legacy: bool) -> TrashAuthority {
    if qualified {
        TrashAuthority::Qualified
    } else if legacy {
        TrashAuthority::ObserveHistorical
    } else {
        TrashAuthority::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TrashInventoryLocation<'a> {
    Temporary,
    Canonical {
        observed: &'a [PathPart<'a>],
        expected: &'a [PathPart<'a>],
    },
}

/// A canonical inventory entry binds both its full operation path and its Sandbox owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_trash_inventory_owner_rule(location, recorded@, expected@, result)))]
pub fn workspace_trash_inventory_owner(
    location: TrashInventoryLocation<'_>,
    recorded: &[u8],
    expected: &[u8],
) -> bool {
    let path_matches = match location {
        TrashInventoryLocation::Temporary => true,
        TrashInventoryLocation::Canonical { observed, expected } => {
            observed.len() == expected.len()
                && path_components_equal(observed, 0, expected, 0, observed.len())
        }
    };
    path_matches && exact_bytes(recorded, expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TrashPermitInspection<'a> {
    Keep,
    Inspect(&'a str),
    Refuse,
}

/// A cleanup record is inspected only if it names one isolated trash entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_permit_inspection_rule(saved, result)))]
pub fn trash_permit_inspection(saved: Option<&str>) -> TrashPermitInspection<'_> {
    match saved {
        None => TrashPermitInspection::Keep,
        Some(saved) if isolated_trash_name(saved.as_bytes()) => {
            TrashPermitInspection::Inspect(saved)
        }
        Some(_) => TrashPermitInspection::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolatedPathObservation {
    Present,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashPermitCleanup {
    Retain,
    Remove,
}

/// If the isolated directory is still present, keep its authorization for the next pass.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_permit_cleanup_rule(observed, result)))]
pub fn trash_permit_cleanup(observed: IsolatedPathObservation) -> TrashPermitCleanup {
    match observed {
        IsolatedPathObservation::Present => TrashPermitCleanup::Retain,
        IsolatedPathObservation::Absent => TrashPermitCleanup::Remove,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashIsolationTarget {
    Existing,
    Derived,
    Refuse,
}

/// Resume an isolated path as-is. Derive a new isolated name for ready or historical entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_isolation_target_rule(entry, result)))]
pub fn trash_isolation_target(entry: TrashEntry) -> TrashIsolationTarget {
    match entry {
        TrashEntry::Isolated => TrashIsolationTarget::Existing,
        TrashEntry::Ready | TrashEntry::Historical => TrashIsolationTarget::Derived,
        _ => TrashIsolationTarget::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TrashHistoricalSource<T> {
    Keep,
    SyncParent(T),
}

/// A historical entry remains held until the retained receipt identifies its source parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_historical_source_rule(observed, result)))]
pub fn trash_historical_source<T>(observed: Option<T>) -> TrashHistoricalSource<T> {
    match observed {
        None => TrashHistoricalSource::Keep,
        Some(parent) => TrashHistoricalSource::SyncParent(parent),
    }
}

/// A retained source may authorize the entry only when it supplies a parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_parent_observed_rule(parent, result)))]
pub fn historical_parent_observed<T>(parent: Option<T>) -> bool {
    parent.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReclaimPreparation {
    Skip,
    AuthorizeOriginal,
    IsolateAndAuthorize,
    SavePermit,
}

/// Apply the authorization and isolation stages in their persisted order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_preparation_rule(permit, result)))]
pub fn reclaim_preparation(permit: ReclaimPermit) -> Result<[ReclaimPreparation; 3], ()> {
    use ReclaimPreparation::*;
    match permit {
        ReclaimPermit::AuthorizeThenIsolate => Ok([AuthorizeOriginal, IsolateAndAuthorize, SavePermit]),
        ReclaimPermit::Isolate => Ok([Skip, IsolateAndAuthorize, SavePermit]),
        ReclaimPermit::AuthorizeIsolated => Ok([AuthorizeOriginal, Skip, SavePermit]),
        ReclaimPermit::Retain => Ok([Skip, Skip, Skip]),
        ReclaimPermit::Refuse => Err(()),
    }
}

/// Return the rightmost separator in the supplied filename prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_last_separator_rule(name@, result)))]
pub fn trash_last_separator(name: &[u8]) -> Option<usize> {
    let mut end = name.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= name@.len(),
        forall |i: int| end <= i < name@.len() ==> #[trigger] name@[i] != b'-',
        decreases end,
    ))]
    while end > 0 {
        end -= 1;
        if name[end] == b'-' {
            return Some(end);
        }
    }
    None
}

/// Offset of the logged operation after the legacy artifact or Workspace prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_log_operation_rule(name@, result)))]
pub fn trash_log_operation(name: &[u8]) -> usize {
    if bytes_at(name, b"~artifact-", 0) {
        return 10;
    }
    if !bytes_at(name, b"workspace-", 0) || name.len() < 75 || name[74] != b'-' {
        return 0;
    }
    let mut index = 10;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 10 <= index <= 74 < name@.len(),
        matches_at(name@, b"workspace-"@, 0),
        !matches_at(name@, b"~artifact-"@, 0),
        name@[74] == b'-',
        forall |i: int| 10 <= i < index ==> #[trigger] name@[i] != b'-',
        decreases 74 - index,
    ))]
    while index < 74 {
        if name[index] == b'-' {
            return 0;
        }
        index += 1;
    }
    75
}

/// A pass may inspect at most the requested number of directory entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_sweep_budget_rule(inspected, maximum, result)))]
pub fn trash_sweep_has_budget(inspected: usize, maximum: usize) -> bool {
    inspected < maximum
}

/// Count one reclaim only if the admitted entry was actually removed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires reclaimed <= _inspected < usize::MAX,
    ensures trash_sweep_count_rule(reclaimed, _inspected, removed, result),
))]
pub fn trash_sweep_count(reclaimed: usize, _inspected: usize, removed: bool) -> usize {
    if removed {
        reclaimed + 1
    } else {
        reclaimed
    }
}

/// A successful shutdown notification stops the sweeper only when shutdown is set.
/// A closed shutdown channel also stops the sweeper.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_sweeper_shutdown_rule(change, shutdown, result)))]
pub fn trash_sweeper_stops<E>(change: Result<(), E>, shutdown: bool) -> bool {
    change.is_err() || shutdown
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashReclaimEffect<P> {
    SyncPermitParent(P),
    ValidateTree(P, u64, u64),
    RecheckEntry(P, u64, u64, u64),
    RemoveTree(P),
    RemovePermit(P),
}

/// Keep the permit until the checked tree has been removed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_reclaim_effects_rule(root, isolated, permit, identity, mount, result)))]
pub fn trash_reclaim_effects<P: Copy>(
    root: P,
    isolated: P,
    permit: P,
    identity: (u64, u64),
    mount: u64,
) -> [TrashReclaimEffect<P>; 5] {
    use TrashReclaimEffect::*;
    [
        SyncPermitParent(root),
        ValidateTree(isolated, identity.0, mount),
        RecheckEntry(isolated, identity.0, identity.1, mount),
        RemoveTree(isolated),
        RemovePermit(permit),
    ]
}

/// Retain the exact decoded native component before deriving its cleanup path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_cleanup_component_rule(component, result)))]
pub fn trash_cleanup_component(component: Option<&str>) -> Result<&str, ()> {
    match component {
        Some(component) => Ok(component),
        None => Err(()),
    }
}
