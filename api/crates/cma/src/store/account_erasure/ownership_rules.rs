//! Ownership observations that protect rows from account erasure.

use super::inventory_set::InventorySet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LiveOwnerRead {
    pub collection: &'static str,
    pub owner_path: &'static str,
    pub audit_owner_path: Option<&'static str>,
    pub require_owner: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures erasure_live_owner_read_rule(set, read),
))]
pub fn live_owner_read(set: InventorySet) -> Option<LiveOwnerRead> {
    use InventorySet::*;

    let (collection, owner_path, audit_owner_path, require_owner) = match set {
        Sandboxes => ("sandboxes", "owner", None, false),
        Workspaces => ("workspaces", "owner", None, false),
        Worktrees => ("worktrees", "owner", None, false),
        Agents => ("agents", "owner", None, false),
        Launches => ("trigger_launches", "owner", None, true),
        Bindings => ("provider_bindings", "record.owner", None, true),
        Triggers => ("trigger_definitions", "owner", None, false),
        Documents => (
            "cma_document_artifacts",
            "owner_subject",
            Some("audit_owner_subject"),
            false,
        ),
        AgentProfiles | WorkspaceProfiles | SandboxProfiles | Reports => return None,
    };
    Some(LiveOwnerRead {
        collection,
        owner_path,
        audit_owner_path,
        require_owner,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SidecarCandidate<'a> {
    pub id: &'a str,
    pub has_live_record: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SidecarIds<'a> {
    Missing {
        field: &'static str,
        ids: Vec<Option<&'a str>>,
    },
    Requested {
        field: &'static str,
    },
    Either {
        primary: &'static str,
        secondary: &'static str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SidecarOwnerRead<'a> {
    pub collection: &'static str,
    pub owner_path: &'static str,
    pub ids: SidecarIds<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures erasure_sidecar_owner_read_rule(set, candidates@, read),
))]
pub fn sidecar_owner_read<'a>(
    set: InventorySet,
    candidates: &[SidecarCandidate<'a>],
) -> Option<SidecarOwnerRead<'a>> {
    match set {
        InventorySet::Launches => Some(SidecarOwnerRead {
            collection: "trigger_launch_input_protocols",
            owner_path: "owner",
            ids: SidecarIds::Requested { field: "_id" },
        }),
        InventorySet::Bindings => Some(SidecarOwnerRead {
            collection: "binding_conversations",
            owner_path: "record.owner",
            ids: SidecarIds::Either {
                primary: "binding_id",
                secondary: "record.binding_id",
            },
        }),
        InventorySet::Agents => {
            let mut ids = Vec::new();
            let mut missing = false;
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant set is Agents, index <= candidates.len(), ids@.len() == index,
                    missing == (exists |i: int| 0 <= i < index && !(#[trigger] candidates@[i]).has_live_record),
                    forall |i: int| 0 <= i < index ==> #[trigger] ids@[i] == missing_sidecar_id(candidates@[i]),
                decreases candidates.len() - index,
            ))]
            while index < candidates.len() {
                let candidate = candidates[index];
                if candidate.has_live_record {
                    ids.push(None);
                } else {
                    #[cfg(verus_keep_ghost)]
                    proof! {
                        assert(exists |i: int| 0 <= i < index + 1 && !(#[trigger] candidates@[i]).has_live_record) by {
                            assert(!candidates@[index as int].has_live_record);
                        }
                    }
                    missing = true;
                    ids.push(Some(candidate.id));
                }
                index += 1;
            }
            if !missing {
                return None;
            }
            Some(SidecarOwnerRead {
                collection: "agent_creation_provenance",
                owner_path: "record.owner.subject",
                ids: SidecarIds::Missing { field: "_id", ids },
            })
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CarrierCustody {
    held: bool,
    #[cfg(verus_keep_ghost)]
    observed: Ghost<Seq<bool>>,
}

#[cfg(verus_keep_ghost)]
verus! {
impl CarrierCustody {
    pub closed spec fn is_held(self) -> bool {
        self.held
    }

    pub closed spec fn observations(self) -> Seq<bool> {
        self.observed@
    }
}
}

#[cfg_attr(verus_keep_ghost, verus_spec(custody =>
    ensures erasure_carrier_custody_start_rule(custody),
))]
pub fn empty_carrier_custody() -> CarrierCustody {
    CarrierCustody {
        held: false,
        #[cfg(verus_keep_ghost)]
        observed: verus_exec_expr!(Ghost(Seq::empty())),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    requires carrier_custody_valid(*old(custody)),
    ensures erasure_carrier_custody_rule(*old(custody), foreign_owner, sidecar_kind, *final(custody)),
))]
pub fn remember_carrier(
    custody: &mut CarrierCustody,
    foreign_owner: bool,
    sidecar_kind: Option<&str>,
) {
    let held_here = foreign_owner || matches!(sidecar_kind, Some(kind) if kind == "organization");
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost before = custody.observations();
        let ghost after = before.push(held_here);
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(after[before.len() as int] == held_here);
        assert(protected_lineage(after) == (protected_lineage(before) || held_here)) by {
            if protected_lineage(after) && !held_here {
                let index = choose |index: int| 0 <= index < after.len() && after[index];
                assert(index < before.len());
                assert(before[index]);
            }
            if protected_lineage(before) {
                let index = choose |index: int| 0 <= index < before.len() && before[index];
                assert(after[index]);
            }
            if held_here {
                assert(after[before.len() as int]);
            }
        };
    }
    custody.held |= held_here;
    #[cfg(verus_keep_ghost)]
    {
        custody.observed = verus_exec_expr!(Ghost(after));
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidateLineageRead {
    pub seed_sandbox_root: bool,
    pub sandbox_paths: [&'static str; 4],
    pub related_paths: [(InventorySet, &'static str); 6],
}

#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures erasure_candidate_lineage_read_rule(set, read),
))]
pub fn candidate_lineage_read(set: InventorySet) -> CandidateLineageRead {
    CandidateLineageRead {
        seed_sandbox_root: matches!(set, InventorySet::Sandboxes),
        sandbox_paths: [
            "sandbox_id",
            "record.sandbox_id",
            "record.resolution.sandbox.id",
            "record.previous.sandbox_id",
        ],
        related_paths: [
            (InventorySet::Workspaces, "workspace_id"),
            (InventorySet::Workspaces, "record.workspace_id"),
            (InventorySet::Worktrees, "worktree_id"),
            (InventorySet::Worktrees, "record.worktree_id"),
            (InventorySet::Agents, "agent_id"),
            (InventorySet::Agents, "record.agent_id"),
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProtectionSeed<'a> {
    OrganizationTarget(bool),
    RetainedCarrier(&'a CarrierCustody),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowProtection {
    Protect,
    ReadLineage,
    Unprotected,
}

/// Already-established custody protects the row before any lineage is read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_row_protection_rule(seed, lineage, plan),
))]
pub fn row_protection(seed: ProtectionSeed<'_>, lineage: Option<&[bool]>) -> RowProtection {
    let already_protected = match seed {
        ProtectionSeed::OrganizationTarget(organization) => organization,
        ProtectionSeed::RetainedCarrier(custody) => custody.held,
    };
    if already_protected {
        return RowProtection::Protect;
    }
    let Some(observations) = lineage else {
        return RowProtection::ReadLineage;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(), !seed_protects(seed), lineage == Some(observations),
            forall |i: int| 0 <= i < index ==> !#[trigger] observations@[i],
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        if observations[index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(protected_lineage(observations@)) by {
                    assert(observations@[index as int]);
                }
            }
            return RowProtection::Protect;
        }
        index += 1;
    }
    RowProtection::Unprotected
}

/// Explicit foreign ownership always protects. Some live kinds also require an owner.
#[cfg_attr(verus_keep_ghost, verus_spec(protected =>
    ensures erasure_owner_protection_rule(subject, owners@, require_owner, protected),
))]
pub fn owner_protection(subject: &str, owners: &[&str], require_owner: bool) -> bool {
    if require_owner && owners.is_empty() {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] owners@[i]@ == subject@,
        decreases owners.len() - index
    ))]
    while index < owners.len() {
        if owners[index] != subject {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(owners@[index as int]@ != subject@);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RootProtection {
    Organization,
    Foreign,
    Unprotected,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_root_protection_rule(subject, owner_kind, owner, plan),
))]
pub fn root_protection(
    subject: &str,
    owner_kind: Option<&str>,
    owner: Option<&str>,
) -> RootProtection {
    if owner_kind == Some("organization") {
        return RootProtection::Organization;
    }
    match owner {
        Some(owner) if owner != subject => RootProtection::Foreign,
        _ => RootProtection::Unprotected,
    }
}

/// The two projected root sources are read in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(reads =>
    ensures erasure_inventory_root_reads_rule(reads),
))]
pub fn inventory_root_reads() -> [(&'static str, &'static str); 2] {
    [
        ("resource_policies", "owner_subject"),
        ("sandboxes", "owner"),
    ]
}

/// An organization always protects its root. Otherwise every retained owner counts.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_inventory_root_protection_rule(subject, owner_kind, owners@, plan),
))]
pub fn inventory_root_protection(
    subject: &str,
    owner_kind: Option<&str>,
    owners: &[&str],
) -> RootProtection {
    if matches!(owner_kind, Some(kind) if kind == "organization") {
        RootProtection::Organization
    } else if owner_protection(subject, owners, false) {
        RootProtection::Foreign
    } else {
        RootProtection::Unprotected
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RootId<'a> {
    pub id: Option<&'a str>,
    pub protected: bool,
}

/// Select the observed root identities that may be read, in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures erasure_unprotected_root_ids_rule(roots@, selected@),
))]
pub fn unprotected_root_ids<'a>(roots: &[RootId<'a>]) -> Vec<&'a str> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= roots.len(),
            selected@ == unprotected_root_prefix(roots@.take(index as int)),
        decreases roots.len() - index,
    ))]
    while index < roots.len() {
        let root = roots[index];
        if !root.protected {
            if let Some(id) = root.id {
                selected.push(id);
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            let next = roots@.take(index + 1);
            assert(next.drop_last() =~= roots@.take(index as int));
            assert(next.last() == root);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(roots@.take(index as int) =~= roots@);
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LIVE_SNAPSHOT_BYTES: usize = 128 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotOwner {
    Malformed,
    Foreign,
    Personal,
}

/// A full Sandbox snapshot must still have the deleting person's scalar owner.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_snapshot_owner_rule(subject, owner, plan),
))]
pub fn snapshot_owner(subject: &str, owner: Option<&str>) -> SnapshotOwner {
    match owner {
        None => SnapshotOwner::Malformed,
        Some(owner) if owner == subject => SnapshotOwner::Personal,
        Some(_) => SnapshotOwner::Foreign,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotObservation<T> {
    InvalidRecord,
    Foreign,
    Personal { row: T, encoded: usize },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotFailure {
    InvalidRecord,
    Capacity,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotFold<T> {
    rows: Vec<T>,
    bytes: usize,
    #[cfg(verus_keep_ghost)]
    observed: Ghost<Seq<SnapshotObservation<T>>>,
}

#[cfg(verus_keep_ghost)]
verus! {
impl<T> SnapshotFold<T> {
    pub closed spec fn retained_rows(self) -> Seq<T> {
        self.rows@
    }

    pub closed spec fn charged_bytes(self) -> usize {
        self.bytes
    }

    pub closed spec fn observations(self) -> Seq<SnapshotObservation<T>> {
        self.observed@
    }
}
}

/// Start at the empty cursor prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(fold =>
    ensures erasure_snapshot_fold_start_rule(fold),
))]
pub fn empty_snapshot_fold<T>() -> SnapshotFold<T> {
    SnapshotFold {
        rows: Vec::new(),
        bytes: 0,
        #[cfg(verus_keep_ghost)]
        observed: verus_exec_expr!(Ghost(Seq::empty())),
    }
}

/// Extend the prefix once, or reject the row without changing the prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_fold_valid(*old(fold)),
    ensures erasure_snapshot_fold_rule(*old(fold), observation, *final(fold), result),
))]
pub fn observe_snapshot<T>(
    fold: &mut SnapshotFold<T>,
    observation: SnapshotObservation<T>,
) -> Result<(), SnapshotFailure> {
    #[cfg(verus_keep_ghost)]
    proof_decl! {
        let ghost next = fold.observations().push(observation);
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(next.drop_last() =~= fold.observations());
        assert(next.last() == observation);
    }
    match observation {
        SnapshotObservation::InvalidRecord => return Err(SnapshotFailure::InvalidRecord),
        SnapshotObservation::Foreign => {}
        SnapshotObservation::Personal { row, encoded } => {
            if encoded > MAX_LIVE_SNAPSHOT_BYTES - fold.bytes {
                return Err(SnapshotFailure::Capacity);
            }
            fold.bytes += encoded;
            fold.rows.push(row);
        }
    }
    #[cfg(verus_keep_ghost)]
    {
        fold.observed = verus_exec_expr!(Ghost(next));
    }
    Ok(())
}

// formal: no decision — Return the rows retained by the checked scan.
pub fn finish_snapshot_fold<T>(fold: SnapshotFold<T>) -> Vec<T> {
    fold.rows
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RefreshSources {
    pub live: [InventorySet; 7],
    pub sidecars: [InventorySet; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(sources =>
    ensures erasure_refresh_sources_rule(sources),
))]
pub fn refresh_sources() -> RefreshSources {
    use InventorySet::*;

    RefreshSources {
        live: [
            Agents, Workspaces, Worktrees, Launches, Bindings, Triggers, Documents,
        ],
        sidecars: [Launches, Bindings],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveRefreshLineage {
    Protect([(InventorySet, &'static str); 4]),
    DiscoverSandboxParents([&'static str; 2]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_live_refresh_lineage_rule(protected, plan),
))]
pub fn live_refresh_lineage(protected: bool) -> LiveRefreshLineage {
    use InventorySet::*;

    if protected {
        LiveRefreshLineage::Protect([
            (Sandboxes, "sandbox_id"),
            (Sandboxes, "record.sandbox_id"),
            (Workspaces, "workspace_id"),
            (Worktrees, "worktree_id"),
        ])
    } else {
        LiveRefreshLineage::DiscoverSandboxParents(["sandbox_id", "record.sandbox_id"])
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(paths =>
    ensures erasure_sidecar_refresh_lineage_rule(protected, paths),
))]
pub fn sidecar_refresh_lineage(protected: bool) -> Option<[(InventorySet, &'static str); 6]> {
    use InventorySet::*;

    if protected {
        Some([
            (Sandboxes, "sandbox_id"),
            (Sandboxes, "record.sandbox_id"),
            (Agents, "agent_id"),
            (Agents, "record.agent_id"),
            (Workspaces, "record.workspace_id"),
            (Worktrees, "record.worktree_id"),
        ])
    } else {
        None
    }
}
