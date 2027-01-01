verus! {

pub open spec fn erasure_live_owner_read_rule(
    set: InventorySet, read: Option<LiveOwnerRead>,
) -> bool {
    let expected = match set {
        InventorySet::Sandboxes => Some(("sandboxes", "owner", None, false)),
        InventorySet::Workspaces => Some(("workspaces", "owner", None, false)),
        InventorySet::Worktrees => Some(("worktrees", "owner", None, false)),
        InventorySet::Agents => Some(("agents", "owner", None, false)),
        InventorySet::Launches => Some(("trigger_launches", "owner", None, true)),
        InventorySet::Bindings => Some(("provider_bindings", "record.owner", None, true)),
        InventorySet::Triggers => Some(("trigger_definitions", "owner", None, false)),
        InventorySet::Documents => Some(("cma_document_artifacts", "owner_subject", Some("audit_owner_subject"), false)),
        _ => None,
    };
    match (expected, read) {
        (None, None) => true,
        (Some((collection, owner, audit, required)), Some(actual)) => {
            &&& actual.collection == collection
            &&& actual.owner_path == owner
            &&& actual.audit_owner_path == audit
            &&& actual.require_owner == required
        }
        _ => false,
    }
}

pub open spec fn protected_lineage(observations: Seq<bool>) -> bool {
    exists |i: int| 0 <= i < observations.len() && #[trigger] observations[i]
}

pub open spec fn missing_sidecar_id(candidate: SidecarCandidate<'_>) -> Option<&str> {
    if candidate.has_live_record { None } else { Some(candidate.id) }
}

pub open spec fn erasure_sidecar_owner_read_rule<'a>(
    set: InventorySet,
    candidates: Seq<SidecarCandidate<'a>>,
    read: Option<SidecarOwnerRead<'a>>,
) -> bool {
    match set {
        InventorySet::Agents => {
            let missing = exists |i: int| 0 <= i < candidates.len() && !(#[trigger] candidates[i]).has_live_record;
            match read {
                None => !missing,
                Some(plan) => {
                    &&& missing
                    &&& plan.collection == "agent_creation_provenance"
                    &&& plan.owner_path == "record.owner.subject"
                    &&& plan.kind_path == "record.owner.kind"
                    &&& (plan.ids matches SidecarIds::Missing { field, ids }
                        && field == "_id" && ids@.len() == candidates.len()
                        && forall |i: int| 0 <= i < candidates.len() ==> #[trigger] ids@[i] == missing_sidecar_id(candidates[i]))
                }
            }
        }
        InventorySet::Launches => read matches Some(plan)
            && plan.collection == "trigger_launch_input_protocols" && plan.owner_path == "owner"
            && plan.kind_path == "record.owner.kind"
            && (plan.ids matches SidecarIds::Requested { field } && field == "_id"),
        InventorySet::Bindings => read matches Some(plan)
            && plan.collection == "binding_conversations" && plan.owner_path == "record.owner"
            && plan.kind_path == "record.owner.kind"
            && (plan.ids matches SidecarIds::Either { primary, secondary }
                && primary == "binding_id" && secondary == "record.binding_id"),
        _ => read is None,
    }
}

pub open spec fn carrier_is_organization(sidecar_kind: Option<&str>) -> bool {
    sidecar_kind matches Some(kind) && kind@ == "organization"@
}

pub open spec fn carrier_custody_valid(custody: CarrierCustody) -> bool {
    custody.is_held() == protected_lineage(custody.observations())
}

pub open spec fn erasure_carrier_custody_start_rule(custody: CarrierCustody) -> bool {
    carrier_custody_valid(custody) && !custody.is_held() && custody.observations().len() == 0
}

pub open spec fn erasure_carrier_custody_rule(
    before: CarrierCustody, foreign_owner: bool, sidecar_kind: Option<&str>, after: CarrierCustody,
) -> bool {
    let held_here = foreign_owner || carrier_is_organization(sidecar_kind);
    &&& carrier_custody_valid(after)
    &&& after.observations() == before.observations().push(held_here)
    &&& after.is_held() == (before.is_held() || held_here)
}

pub open spec fn erasure_candidate_lineage_read_rule(
    set: InventorySet, read: CandidateLineageRead,
) -> bool {
    use CandidateLineageKind::*;

    &&& read.seed_sandbox_root == (set is Sandboxes)
    &&& read.owner_fields@ =~= seq!["owner", "owner_subject", "audit_owner_subject", "record.owner"]
    &&& read.sandbox_paths@ =~= seq![
        "sandbox_id", "record.sandbox_id", "record.resolution.sandbox.id", "record.previous.sandbox_id",
    ]
    &&& read.related_paths@ =~= seq![
        (Workspace, "workspace_id"),
        (Workspace, "record.workspace_id"),
        (Worktree, "worktree_id"),
        (Worktree, "record.worktree_id"),
        (Agent, "agent_id"),
        (Agent, "record.agent_id"),
    ]
    &&& read.binding_fields@ =~= seq!["binding_id", "record.binding_id"]
}

pub open spec fn candidate_lineage_valid(lineage: &CandidateLineage) -> bool {
    &&& vstd::laws_eq::obeys_deep_eq::<String>()
    &&& vstd::std_specs::hash::hash_set_inv(&lineage.sandboxes)
    &&& vstd::std_specs::hash::hash_set_inv(&lineage.workspaces)
    &&& vstd::std_specs::hash::hash_set_inv(&lineage.worktrees)
    &&& vstd::std_specs::hash::hash_set_inv(&lineage.agents)
}

pub open spec fn erasure_candidate_lineage_start_rule(lineage: CandidateLineage) -> bool {
    &&& candidate_lineage_valid(&lineage)
    &&& lineage.sandboxes.deep_view() =~= Set::<Seq<char>>::empty()
    &&& lineage.workspaces.deep_view() =~= Set::<Seq<char>>::empty()
    &&& lineage.worktrees.deep_view() =~= Set::<Seq<char>>::empty()
    &&& lineage.agents.deep_view() =~= Set::<Seq<char>>::empty()
}

pub open spec fn candidate_lineage_ids_prefix(
    prior: Set<Seq<char>>, identities: Seq<&str>, count: nat,
) -> Set<Seq<char>>
    decreases count,
{
    if count == 0 {
        prior
    } else {
        candidate_lineage_ids_prefix(prior, identities, (count - 1) as nat)
            .insert(identities[count - 1]@)
    }
}

pub open spec fn candidate_lineage_bucket(
    before: Set<Seq<char>>, chosen: bool, identities: Seq<&str>,
) -> Set<Seq<char>> {
    if chosen { candidate_lineage_ids_prefix(before, identities, identities.len()) } else { before }
}

pub open spec fn erasure_candidate_lineage_fold_rule(
    before: &CandidateLineage, kind: CandidateLineageKind, identities: Seq<&str>, after: &CandidateLineage,
) -> bool {
    &&& candidate_lineage_valid(after)
    &&& after.sandboxes.deep_view() == candidate_lineage_bucket(before.sandboxes.deep_view(), kind is Sandbox, identities)
    &&& after.workspaces.deep_view() == candidate_lineage_bucket(before.workspaces.deep_view(), kind is Workspace, identities)
    &&& after.worktrees.deep_view() == candidate_lineage_bucket(before.worktrees.deep_view(), kind is Worktree, identities)
    &&& after.agents.deep_view() == candidate_lineage_bucket(before.agents.deep_view(), kind is Agent, identities)
}

pub open spec fn seed_protects(seed: ProtectionSeed<'_>) -> bool {
    match seed {
        ProtectionSeed::OrganizationTarget(organization) => organization,
        ProtectionSeed::RetainedCarrier(custody) => custody.is_held(),
    }
}

pub open spec fn erasure_row_protection_rule(
    seed: ProtectionSeed<'_>, lineage: Option<&[bool]>, plan: RowProtection,
) -> bool {
    if seed_protects(seed) {
        plan is Protect
    } else {
        match lineage {
            None => plan is ReadLineage,
            Some(observations) => if protected_lineage(observations@) {
                plan is Protect
            } else {
                plan is Unprotected
            },
        }
    }
}

pub open spec fn erasure_owner_protection_rule(
    subject: &str, owners: Seq<&str>, require_owner: bool, protected: bool,
) -> bool {
    protected == ((require_owner && owners.len() == 0)
        || exists |i: int| 0 <= i < owners.len() && #[trigger] owners[i]@ != subject@)
}

pub open spec fn erasure_root_protection_rule(
    subject: &str, owner_kind: Option<&str>, owner: Option<&str>, plan: RootProtection,
) -> bool {
    let organization = owner_kind matches Some(kind) && kind@ == "organization"@;
    let foreign = owner matches Some(owner) && owner@ != subject@;
    if organization {
        plan is Organization
    } else if foreign {
        plan is Foreign
    } else {
        plan is Unprotected
    }
}

pub open spec fn erasure_history_parent_rule(
    subject: &str,
    interested: bool,
    owner_kind: Option<&str>,
    policy_owner: Option<&str>,
    sandbox_owner: Option<&str>,
    plan: RootProtection,
) -> bool {
    if interested {
        let owner = if policy_owner.is_some() { policy_owner } else { sandbox_owner };
        erasure_root_protection_rule(subject, owner_kind, owner, plan)
    } else {
        plan is Unprotected
    }
}

pub open spec fn history_root_paths<'a>(fields: Seq<(InventorySet, &'a str)>) -> Seq<&'a str>
    decreases fields.len(),
{
    if fields.len() == 0 {
        Seq::empty()
    } else {
        let prefix = history_root_paths(fields.drop_last());
        let (set, path) = fields.last();
        if set is Sandboxes { prefix.push(path) } else { prefix }
    }
}

pub open spec fn erasure_history_read_rule(
    fields: Seq<(InventorySet, &str)>, attribution: &[&str], read: HistoryRootRead<'_>,
) -> bool {
    &&& read.roots@ == history_root_paths(fields)
    &&& if attribution@.len() == 0 {
        read.attribution matches HistoryAttributionRead::CachedParent(path)
            && path@ == "record.sandbox_id"@
    } else {
        read.attribution matches HistoryAttributionRead::SubjectPaths(paths) && paths@ == attribution@
    }
}

pub open spec fn history_attribution_len(evidence: HistoryAttribution<'_>) -> nat {
    match evidence {
        HistoryAttribution::CachedParents(parents) => parents@.len(),
        HistoryAttribution::Subject { observed, .. } => observed@.len(),
    }
}

pub open spec fn history_attribution_matches(evidence: HistoryAttribution<'_>, i: int) -> bool {
    match evidence {
        HistoryAttribution::CachedParents(parents) => parents@[i],
        HistoryAttribution::Subject { subject, observed } => observed@[i]@ == subject@,
    }
}

pub open spec fn history_attribution_holds(evidence: HistoryAttribution<'_>) -> bool {
    exists |i: int| 0 <= i < history_attribution_len(evidence) && #[trigger] history_attribution_matches(evidence, i)
}

pub open spec fn erasure_history_match_rule(evidence: HistoryAttribution<'_>, attribution: HistoryMatch) -> bool {
    attribution.matches_subject() == history_attribution_holds(evidence)
}

pub open spec fn erasure_history_roots_rule(
    before: &HashSet<String>, attribution: HistoryMatch, ids: Seq<&str>, after: &HashSet<String>,
) -> bool {
    &&& vstd::std_specs::hash::hash_set_inv(after)
    &&& after.deep_view() == if attribution.matches_subject() {
        candidate_lineage_ids_prefix(before.deep_view(), ids, ids.len())
    } else {
        before.deep_view()
    }
}

pub open spec fn history_page_roots_prefix(
    rows: Seq<HistoryPageRow<'_>>, count: nat, subject: Option<usize>,
) -> Set<Seq<char>>
    decreases count,
{
    if count == 0 {
        Set::empty()
    } else {
        let row = rows[count - 1];
        let prior = history_page_roots_prefix(rows, (count - 1) as nat, subject);
        let attributed = match subject {
            None => true,
            Some(i) => i < row.attributions@.len() && row.attributions@[i as int].matches_subject(),
        };
        candidate_lineage_bucket(prior, attributed, row.roots@)
    }
}

pub open spec fn erasure_history_page_roots_rule(
    rows: Seq<HistoryPageRow<'_>>, subjects: usize, result: HistoryPageRoots,
) -> bool {
    &&& result.query.deep_view() == history_page_roots_prefix(rows, rows.len(), None)
    &&& result.interested@.len() == subjects
    &&& forall |i: int| 0 <= i < subjects ==> (#[trigger] result.interested@[i]).deep_view()
        == history_page_roots_prefix(rows, rows.len(), Some(i as usize))
}

pub open spec fn erasure_history_admission_rule(
    attribution: HistoryMatch, protected: Seq<bool>, admitted: bool,
) -> bool {
    admitted == (attribution.matches_subject() && !protected_lineage(protected))
}

pub open spec fn erasure_history_field_rule(
    set: InventorySet, path: &str, scalar_id: bool, protect: bool, action: HistoryFieldAction,
) -> bool {
    if path@ == "_id"@ && !scalar_id {
        action is InvalidIdentity
    } else if protect {
        if set is Sandboxes { action is ProtectSandbox } else { action is Ignore }
    } else {
        action matches HistoryFieldAction::AddInventory(actual) && actual == set
    }
}

pub open spec fn erasure_inventory_root_reads_rule(reads: [(&'static str, &'static str); 2]) -> bool {
    reads@ =~= seq![("resource_policies", "owner_subject"), ("sandboxes", "owner")]
}

pub open spec fn erasure_inventory_root_protection_rule(
    subject: &str, owner_kind: Option<&str>, owners: Seq<&str>, plan: RootProtection,
) -> bool {
    if owner_kind matches Some(kind) && kind@ == "organization"@ {
        plan is Organization
    } else if exists |i: int| 0 <= i < owners.len() && #[trigger] owners[i]@ != subject@ {
        plan is Foreign
    } else {
        plan is Unprotected
    }
}

pub open spec fn unprotected_root_prefix<'a>(roots: Seq<RootId<'a>>) -> Seq<&'a str>
    decreases roots.len(),
{
    if roots.len() == 0 {
        Seq::empty()
    } else {
        let prior = unprotected_root_prefix(roots.drop_last());
        let last = roots.last();
        match (last.id, last.protected) {
            (Some(id), false) => prior.push(id),
            _ => prior,
        }
    }
}

pub open spec fn erasure_unprotected_root_ids_rule<'a>(
    roots: Seq<RootId<'a>>, selected: Seq<&'a str>,
) -> bool {
    selected == unprotected_root_prefix(roots)
}

pub open spec fn erasure_snapshot_owner_rule(
    subject: &str, owner: Option<&str>, plan: SnapshotOwner,
) -> bool {
    match owner {
        None => plan is Malformed,
        Some(owner) => if owner@ == subject@ { plan is Personal } else { plan is Foreign },
    }
}

pub open spec fn snapshot_fold_step<T>(
    rows: Seq<T>, bytes: int, observation: SnapshotObservation<T>,
) -> Result<(Seq<T>, int), SnapshotFailure> {
    match observation {
        SnapshotObservation::InvalidRecord => Err(SnapshotFailure::InvalidRecord),
        SnapshotObservation::Foreign => Ok((rows, bytes)),
        SnapshotObservation::Personal { row, encoded } =>
            if bytes + encoded <= MAX_LIVE_SNAPSHOT_BYTES {
                Ok((rows.push(row), bytes + encoded))
            } else {
                Err(SnapshotFailure::Capacity)
            },
    }
}

/// The modeled fold returns the first failure, or the complete retained prefix and bytes.
pub open spec fn snapshot_fold_model<T>(
    observations: Seq<SnapshotObservation<T>>,
) -> Result<(Seq<T>, int), SnapshotFailure>
    decreases observations.len(),
{
    if observations.len() == 0 {
        Ok((Seq::empty(), 0))
    } else {
        match snapshot_fold_model(observations.drop_last()) {
            Err(error) => Err(error),
            Ok((rows, bytes)) => snapshot_fold_step(rows, bytes, observations.last()),
        }
    }
}

pub open spec fn snapshot_fold_valid<T>(fold: SnapshotFold<T>) -> bool {
    fold.charged_bytes() <= MAX_LIVE_SNAPSHOT_BYTES
        && snapshot_fold_model(fold.observations()) == Ok((fold.retained_rows(), fold.charged_bytes() as int))
}

pub open spec fn erasure_snapshot_fold_start_rule<T>(fold: SnapshotFold<T>) -> bool {
    snapshot_fold_valid(fold) && fold.observations().len() == 0 && fold.retained_rows().len() == 0
        && fold.charged_bytes() == 0
}

pub open spec fn erasure_snapshot_fold_rule<T>(
    before: SnapshotFold<T>, observation: SnapshotObservation<T>, after: SnapshotFold<T>,
    result: Result<(), SnapshotFailure>,
) -> bool {
    &&& snapshot_fold_valid(after)
    &&& match snapshot_fold_step(before.retained_rows(), before.charged_bytes() as int, observation) {
        Ok((rows, bytes)) => {
            &&& result == Ok(())
            &&& after.observations() == before.observations().push(observation)
            &&& after.retained_rows() == rows
            &&& after.charged_bytes() == bytes
        },
        Err(error) => result == Err(error) && after == before,
    }
}

pub open spec fn erasure_refresh_sources_rule(sources: RefreshSources) -> bool {
    use InventorySet::*;

    &&& sources.live@ =~= seq![Agents, Workspaces, Worktrees, Launches, Bindings, Triggers, Documents]
    &&& sources.sidecars@ =~= seq![Launches, Bindings]
}

pub open spec fn erasure_live_refresh_lineage_rule(protected: bool, plan: LiveRefreshLineage) -> bool {
    use InventorySet::*;

    match plan {
        LiveRefreshLineage::Protect(paths) =>
            protected && paths@ =~= seq![
                (Sandboxes, "sandbox_id"),
                (Sandboxes, "record.sandbox_id"),
                (Workspaces, "workspace_id"),
                (Worktrees, "worktree_id"),
            ],
        LiveRefreshLineage::DiscoverSandboxParents(paths) =>
            !protected && paths@ =~= seq!["sandbox_id", "record.sandbox_id"],
    }
}

pub open spec fn erasure_sidecar_refresh_lineage_rule(
    protected: bool, paths: Option<[(InventorySet, &'static str); 6]>,
) -> bool {
    use InventorySet::*;

    match paths {
        Some(paths) => protected && paths@ =~= seq![
            (Sandboxes, "sandbox_id"),
            (Sandboxes, "record.sandbox_id"),
            (Agents, "agent_id"),
            (Agents, "record.agent_id"),
            (Workspaces, "record.workspace_id"),
            (Worktrees, "record.worktree_id"),
        ],
        None => !protected,
    }
}

pub open spec fn candidate_slots_valid(candidate: CandidateProtection<'_>, size: nat) -> bool {
    &&& forall |i: int| 0 <= i < candidate.root_slots@.len() ==> #[trigger] candidate.root_slots@[i] < size
    &&& forall |i: int| 0 <= i < candidate.protected_slots@.len() ==> #[trigger] candidate.protected_slots@[i] < size
}

pub open spec fn candidate_slots_fit(candidates: Seq<CandidateProtection<'_>>, size: nat) -> bool {
    forall |i: int| 0 <= i < candidates.len() ==> candidate_slots_valid(#[trigger] candidates[i], size)
}

pub open spec fn any_candidate_root(protected: Seq<bool>, roots: Seq<usize>, count: int) -> bool {
    exists |i: int| 0 <= i < count && protected[#[trigger] roots[i] as int]
}

pub open spec fn candidate_slot_written(slots: Seq<usize>, count: int, slot: int) -> bool {
    exists |i: int| 0 <= i < count && #[trigger] slots[i] as int == slot
}

pub open spec fn candidate_new_root_bits(protected: Seq<bool>, slots: Seq<usize>) -> Seq<bool> {
    Seq::new(protected.len(), |i: int| protected[i] || candidate_slot_written(slots, slots.len() as int, i))
}

pub open spec fn candidate_order_prefix(
    initial: Seq<bool>, candidates: Seq<CandidateProtection<'_>>,
) -> (Seq<bool>, Seq<bool>)
    decreases candidates.len(),
{
    if candidates.len() == 0 {
        (initial, Seq::empty())
    } else {
        let (prior, verdicts) = candidate_order_prefix(initial, candidates.drop_last());
        let candidate = candidates.last();
        let held = candidate.custody.is_held() || any_candidate_root(prior, candidate.root_slots@, candidate.root_slots@.len() as int);
        let roots = if held { candidate_new_root_bits(prior, candidate.protected_slots@) } else { prior };
        (roots, verdicts.push(held))
    }
}

pub open spec fn erasure_candidate_order_rule(
    initial: Seq<bool>, candidates: Seq<CandidateProtection<'_>>, verdicts: Seq<bool>,
) -> bool {
    verdicts == candidate_order_prefix(initial, candidates).1
}

pub open spec fn erasure_refresh_followups_rule(reads: RefreshFollowups) -> bool {
    &&& reads.launches is Launches
    &&& reads.share_parents is Sandboxes
    &&& reads.share_collection == "resource_shares"
    &&& reads.share_parent_field == "sandbox_id"
}

pub open spec fn erasure_protected_root_cache_rule(set: InventorySet, cache: bool) -> bool {
    cache == (set is Sandboxes)
}

pub open spec fn erasure_keep_unprotected_rule(protected: Seq<bool>, keep: Seq<bool>) -> bool {
    &&& keep.len() == protected.len()
    &&& forall |i: int| 0 <= i < protected.len() ==> #[trigger] keep[i] == !protected[i]
}

}
