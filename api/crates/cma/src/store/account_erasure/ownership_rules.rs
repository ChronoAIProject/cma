//! Ownership observations that protect rows from account erasure.

use super::inventory_set::InventorySet;
use std::collections::HashSet;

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
    pub kind_path: &'static str,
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
            kind_path: "record.owner.kind",
            ids: SidecarIds::Requested { field: "_id" },
        }),
        InventorySet::Bindings => Some(SidecarOwnerRead {
            collection: "binding_conversations",
            owner_path: "record.owner",
            kind_path: "record.owner.kind",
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
                kind_path: "record.owner.kind",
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateLineageKind {
    Sandbox,
    Workspace,
    Worktree,
    Agent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidateLineageRead {
    pub seed_sandbox_root: bool,
    pub owner_fields: [&'static str; 4],
    pub sandbox_paths: [&'static str; 4],
    pub related_paths: [(CandidateLineageKind, &'static str); 6],
    pub binding_fields: [&'static str; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures erasure_candidate_lineage_read_rule(set, read),
))]
pub fn candidate_lineage_read(set: InventorySet) -> CandidateLineageRead {
    use CandidateLineageKind::*;

    CandidateLineageRead {
        seed_sandbox_root: matches!(set, InventorySet::Sandboxes),
        owner_fields: [
            "owner",
            "owner_subject",
            "audit_owner_subject",
            "record.owner",
        ],
        sandbox_paths: [
            "sandbox_id",
            "record.sandbox_id",
            "record.resolution.sandbox.id",
            "record.previous.sandbox_id",
        ],
        related_paths: [
            (Workspace, "workspace_id"),
            (Workspace, "record.workspace_id"),
            (Worktree, "worktree_id"),
            (Worktree, "record.worktree_id"),
            (Agent, "agent_id"),
            (Agent, "record.agent_id"),
        ],
        binding_fields: ["binding_id", "record.binding_id"],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidateLineage {
    pub sandboxes: HashSet<String>,
    pub workspaces: HashSet<String>,
    pub worktrees: HashSet<String>,
    pub agents: HashSet<String>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(lineage =>
    ensures erasure_candidate_lineage_start_rule(lineage),
))]
pub fn empty_candidate_lineage() -> CandidateLineage {
    let lineage = CandidateLineage {
        sandboxes: HashSet::new(),
        workspaces: HashSet::new(),
        worktrees: HashSet::new(),
        agents: HashSet::new(),
    };
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        broadcast use vstd::laws_eq::group_laws_eq;
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
    }
    lineage
}

/// Add all extracted IDs to their resource family, preserving earlier IDs and other families.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires candidate_lineage_valid(old(lineage)),
    ensures erasure_candidate_lineage_fold_rule(old(lineage), kind, identities@, final(lineage)),
))]
pub fn retain_candidate_lineage(
    lineage: &mut CandidateLineage,
    kind: CandidateLineageKind,
    identities: &[&str],
) {
    let target = match kind {
        CandidateLineageKind::Sandbox => &mut lineage.sandboxes,
        CandidateLineageKind::Workspace => &mut lineage.workspaces,
        CandidateLineageKind::Worktree => &mut lineage.worktrees,
        CandidateLineageKind::Agent => &mut lineage.agents,
    };
    #[cfg(verus_keep_ghost)]
    proof_decl! { let ghost original = target.deep_view(); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= identities.len(),
            vstd::std_specs::hash::hash_set_inv(target),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            target.deep_view() == candidate_lineage_ids_prefix(original, identities@, index as nat),
        decreases identities.len() - index,
    ))]
    while index < identities.len() {
        let id = identities[index].to_owned();
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost before = *target;
            let ghost incoming = id;
        }
        let _inserted = target.insert(id);
        #[cfg(verus_keep_ghost)]
        proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, target, incoming, _inserted,
            );
        }
        index += 1;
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

/// Protect a parent only for a subject whose historical rows name that root.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_history_parent_rule(subject, interested, owner_kind, policy_owner, sandbox_owner, plan),
))]
pub fn history_parent_protection(
    subject: &str,
    interested: bool,
    owner_kind: Option<&str>,
    policy_owner: Option<&str>,
    sandbox_owner: Option<&str>,
) -> RootProtection {
    if !interested {
        return RootProtection::Unprotected;
    }
    let owner = match policy_owner {
        Some(_) => policy_owner,
        None => sandbox_owner,
    };
    root_protection(subject, owner_kind, owner)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryAttributionRead<'a> {
    CachedParent(&'static str),
    SubjectPaths(&'a [&'a str]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoryRootRead<'a> {
    pub roots: Vec<&'a str>,
    pub attribution: HistoryAttributionRead<'a>,
}

/// Select all Sandbox paths and the source's exact attribution read.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures erasure_history_read_rule(fields@, attribution, read),
))]
pub fn history_root_read<'a>(
    fields: &[(InventorySet, &'a str)],
    attribution: &'a [&'a str],
) -> HistoryRootRead<'a> {
    let mut roots = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            roots@ == history_root_paths(fields@.take(index as int)),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (set, path) = fields[index];
        if matches!(set, InventorySet::Sandboxes) {
            roots.push(path);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            let prefix = fields@.take(index + 1);
            assert(prefix.drop_last() =~= fields@.take(index as int));
            assert(prefix.last() == fields@[index as int]);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(fields@.take(fields.len() as int) =~= fields@);
    }
    let attribution = if attribution.is_empty() {
        HistoryAttributionRead::CachedParent("record.sandbox_id")
    } else {
        HistoryAttributionRead::SubjectPaths(attribution)
    };
    HistoryRootRead { roots, attribution }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HistoryAttribution<'a> {
    CachedParents(&'a [bool]),
    Subject {
        subject: &'a str,
        observed: &'a [&'a str],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HistoryMatch {
    matched: bool,
}

#[cfg(verus_keep_ghost)]
verus! {
impl HistoryMatch {
    pub closed spec fn matches_subject(self) -> bool {
        self.matched
    }
}
}

/// Resolve the subject match against every observed owner or cached parent.
#[cfg_attr(verus_keep_ghost, verus_spec(attribution =>
    ensures erasure_history_match_rule(evidence, attribution),
))]
pub fn match_history_row(evidence: HistoryAttribution<'_>) -> HistoryMatch {
    let count = match evidence {
        HistoryAttribution::CachedParents(parents) => parents.len(),
        HistoryAttribution::Subject { observed, .. } => observed.len(),
    };
    let mut index = 0;
    let mut matched = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= count, count == history_attribution_len(evidence),
            matched ==> history_attribution_holds(evidence),
            !matched ==> forall |i: int| 0 <= i < index ==> !#[trigger] history_attribution_matches(evidence, i),
        decreases count - index,
    ))]
    while index < count && !matched {
        matched = match evidence {
            HistoryAttribution::CachedParents(parents) => parents[index],
            HistoryAttribution::Subject { subject, observed } => observed[index] == subject,
        };
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(matched == history_attribution_matches(evidence, index as int));
            if matched {
                assert(history_attribution_holds(evidence));
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(HistoryMatch::matches_subject);
    }
    HistoryMatch { matched }
}

/// Keep each projected root exactly when the row belongs to this subject.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires vstd::std_specs::hash::hash_set_inv(old(roots)),
        vstd::laws_eq::obeys_deep_eq::<String>(),
    ensures erasure_history_roots_rule(old(roots), attribution, observed@, final(roots)),
))]
pub fn retain_history_roots(
    roots: &mut HashSet<String>,
    attribution: HistoryMatch,
    observed: &[&str],
) {
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(HistoryMatch::matches_subject);
    }
    if !attribution.matched {
        return;
    }
    #[cfg(verus_keep_ghost)]
    proof_decl! { let ghost original = roots.deep_view(); }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            attribution.matches_subject(),
            vstd::std_specs::hash::hash_set_inv(roots),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            roots.deep_view() == candidate_lineage_ids_prefix(original, observed@, index as nat),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let id = observed[index].to_owned();
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost before = *roots;
            let ghost incoming = id;
        }
        let _inserted = roots.insert(id);
        #[cfg(verus_keep_ghost)]
        proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, roots, incoming, _inserted,
            );
        }
        index += 1;
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoryPageRow<'a> {
    pub roots: Vec<&'a str>,
    pub attributions: Vec<HistoryMatch>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoryPageRoots {
    pub query: HashSet<String>,
    pub interested: Vec<HashSet<String>>,
}

/// Fold the same complete historical page into the query and each subject's interests.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_history_page_roots_rule(rows@, subjects, result),
))]
pub fn history_page_roots(rows: &[HistoryPageRow<'_>], subjects: usize) -> HistoryPageRoots {
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(vstd::laws_eq::obeys_deep_eq);
        broadcast use vstd::laws_eq::group_laws_eq;
        assert(vstd::laws_eq::obeys_deep_eq::<String>());
        reveal(HistoryMatch::matches_subject);
    }
    let mut query = HashSet::new();
    let mut row = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant row <= rows.len(), vstd::std_specs::hash::hash_set_inv(&query),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            query.deep_view() == history_page_roots_prefix(rows@, row as nat, None),
        decreases rows.len() - row,
    ))]
    while row < rows.len() {
        retain_history_roots(&mut query, HistoryMatch { matched: true }, &rows[row].roots);
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(history_page_roots_prefix, 2); }
        row += 1;
    }
    let mut interested = Vec::<HashSet<String>>::with_capacity(subjects);
    let mut subject = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant subject <= subjects, interested@.len() == subject,
            vstd::laws_eq::obeys_deep_eq::<String>(),
            query.deep_view() == history_page_roots_prefix(rows@, rows@.len(), None),
            forall |i: int| 0 <= i < subject ==> (#[trigger] interested@[i]).deep_view()
                == history_page_roots_prefix(rows@, rows@.len(), Some(i as usize)),
        decreases subjects - subject,
    ))]
    while subject < subjects {
        let mut roots = HashSet::new();
        let mut row = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant row <= rows.len(), vstd::std_specs::hash::hash_set_inv(&roots),
                vstd::laws_eq::obeys_deep_eq::<String>(),
                roots.deep_view() == history_page_roots_prefix(rows@, row as nat, Some(subject)),
            decreases rows.len() - row,
        ))]
        while row < rows.len() {
            let evidence = &rows[row];
            let matched = if subject < evidence.attributions.len() {
                evidence.attributions[subject]
            } else {
                HistoryMatch { matched: false }
            };
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(matched.matches_subject() == (subject < evidence.attributions@.len()
                    && evidence.attributions@[subject as int].matches_subject()));
            }
            retain_history_roots(&mut roots, matched, &evidence.roots);
            #[cfg(verus_keep_ghost)]
            proof! { reveal_with_fuel(history_page_roots_prefix, 2); }
            row += 1;
        }
        interested.push(roots);
        subject += 1;
    }
    HistoryPageRoots { query, interested }
}

/// Admit a matched history row only while all of its observed roots are unprotected.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures erasure_history_admission_rule(attribution, protected@, admitted),
))]
pub fn admit_history_row(attribution: HistoryMatch, protected: &[bool]) -> bool {
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal(HistoryMatch::matches_subject);
    }
    if !attribution.matched {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= protected.len(), attribution.matches_subject(),
            forall |i: int| 0 <= i < index ==> !#[trigger] protected@[i],
        decreases protected.len() - index,
    ))]
    while index < protected.len() {
        if protected[index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(protected_lineage(protected@)) by {
                    assert(protected@[index as int]);
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HistoryFieldAction {
    InvalidIdentity,
    AddInventory(InventorySet),
    ProtectSandbox,
    Ignore,
}

/// Validate a required scalar identity before choosing the source's effect.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_history_field_rule(set, path, scalar_id, protect, action),
))]
pub fn history_field_action(
    set: InventorySet,
    path: &str,
    scalar_id: bool,
    protect: bool,
) -> HistoryFieldAction {
    if path == "_id" && !scalar_id {
        HistoryFieldAction::InvalidIdentity
    } else if !protect {
        HistoryFieldAction::AddInventory(set)
    } else if matches!(set, InventorySet::Sandboxes) {
        HistoryFieldAction::ProtectSandbox
    } else {
        HistoryFieldAction::Ignore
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidateProtection<'a> {
    pub custody: &'a CarrierCustody,
    pub root_slots: Vec<usize>,
    pub protected_slots: Vec<usize>,
}

/// Resolve candidates in scan order, using the root protection established so far.
#[cfg_attr(verus_keep_ghost, verus_spec(verdicts =>
    requires candidate_slots_fit(candidates@, initially_protected@.len()),
    ensures erasure_candidate_order_rule(initially_protected@, candidates@, verdicts@),
))]
pub fn protect_candidates_in_order(
    initially_protected: Vec<bool>,
    candidates: &[CandidateProtection<'_>],
) -> Vec<bool> {
    #[cfg(verus_keep_ghost)]
    proof_decl! { let ghost initial = initially_protected@; }
    let mut protected = initially_protected;
    let mut verdicts = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= candidates.len(), protected.len() == initial.len(),
            candidate_slots_fit(candidates@, initial.len()),
            (protected@, verdicts@) == candidate_order_prefix(initial, candidates@.take(index as int)),
        decreases candidates.len() - index,
    ))]
    while index < candidates.len() {
        let candidate = &candidates[index];
        #[cfg(verus_keep_ghost)]
        proof_decl! {
            let ghost before = protected@;
            let ghost previous = verdicts@;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(candidate_slots_valid(*candidate, protected@.len()));
        }
        let mut held = candidate.custody.held;
        let mut read = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant read <= candidate.root_slots.len(),
                candidate_slots_valid(*candidate, protected@.len()),
                held == (candidate.custody.is_held() || any_candidate_root(protected@, candidate.root_slots@, read as int)),
            decreases candidate.root_slots.len() - read,
        ))]
        while read < candidate.root_slots.len() && !held {
            held = protected[candidate.root_slots[read]];
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(any_candidate_root(protected@, candidate.root_slots@, read + 1) == held) by {
                    if held {
                        assert(protected@[candidate.root_slots@[read as int] as int]);
                    } else if any_candidate_root(protected@, candidate.root_slots@, read + 1) {
                        let found = choose |found: int| 0 <= found < read + 1
                            && protected@[candidate.root_slots@[found] as int];
                        assert(found < read);
                    }
                };
            }
            read += 1;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(held == (candidate.custody.is_held()
                || any_candidate_root(before, candidate.root_slots@, candidate.root_slots.len() as int))) by {
                if held && !candidate.custody.is_held() {
                    let found = choose |found: int| 0 <= found < read
                        && before[candidate.root_slots@[found] as int];
                    assert(found < candidate.root_slots.len());
                }
            };
        }
        if held {
            let mut count = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant count <= candidate.protected_slots.len(), protected.len() == before.len(),
                    candidate_slots_valid(*candidate, before.len()),
                    forall |slot: int| 0 <= slot < protected.len() ==> #[trigger] protected@[slot]
                        == (before[slot] || candidate_slot_written(candidate.protected_slots@, count as int, slot)),
                decreases candidate.protected_slots.len() - count,
            ))]
            while count < candidate.protected_slots.len() {
                let slot = candidate.protected_slots[count];
                #[cfg(verus_keep_ghost)]
                proof_decl! { let ghost prior = protected@; }
                protected[slot] = true;
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert forall |position: int| 0 <= position < protected.len()
                        implies (#[trigger] protected@[position])
                            == (before[position] || candidate_slot_written(candidate.protected_slots@, count + 1, position))
                    by {
                        if position == slot {
                            assert(candidate.protected_slots@[count as int] as int == position);
                        } else {
                            assert(protected@[position] == prior[position]);
                            if candidate_slot_written(candidate.protected_slots@, count + 1, position) {
                                let written = choose |written: int| 0 <= written < count + 1
                                    && candidate.protected_slots@[written] as int == position;
                                assert(written < count);
                            }
                        }
                    }
                }
                count += 1;
            }
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(protected@ =~= candidate_new_root_bits(before, candidate.protected_slots@));
            }
        }
        verdicts.push(held);
        #[cfg(verus_keep_ghost)]
        proof! {
            let next = candidates@.take(index + 1);
            assert(next.drop_last() =~= candidates@.take(index as int));
            assert(next.last() == *candidate);
            assert(verdicts@ == previous.push(held));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(candidates@.take(index as int) =~= candidates@); }
    verdicts
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RefreshFollowups {
    pub launches: InventorySet,
    pub share_parents: InventorySet,
    pub share_collection: &'static str,
    pub share_parent_field: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reads =>
    ensures erasure_refresh_followups_rule(reads),
))]
pub fn refresh_followups() -> RefreshFollowups {
    RefreshFollowups {
        launches: InventorySet::Launches,
        share_parents: InventorySet::Sandboxes,
        share_collection: "resource_shares",
        share_parent_field: "sandbox_id",
    }
}

/// Only protected Sandboxes belong to the cache that is revalidated.
#[cfg_attr(verus_keep_ghost, verus_spec(cache =>
    ensures erasure_protected_root_cache_rule(set, cache),
))]
pub fn cache_protected_root(set: InventorySet) -> bool {
    matches!(set, InventorySet::Sandboxes)
}

/// Keep precisely the entries observed outside the protected set.
#[cfg_attr(verus_keep_ghost, verus_spec(keep =>
    ensures erasure_keep_unprotected_rule(protected@, keep@),
))]
pub fn keep_unprotected(protected: &[bool]) -> Vec<bool> {
    let mut keep = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= protected.len(), keep@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] keep@[i] == !protected@[i],
        decreases protected.len() - index,
    ))]
    while index < protected.len() {
        keep.push(!protected[index]);
        index += 1;
    }
    keep
}
