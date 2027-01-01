use cma::store::account_erasure::{
    inventory_set::InventorySet,
    ownership_rules::{
        cache_protected_root, keep_unprotected, refresh_followups,
        empty_candidate_lineage, retain_candidate_lineage, candidate_lineage_ids_prefix, CandidateLineageKind,
        any_candidate_root, candidate_new_root_bits, candidate_order_prefix, candidate_slots_fit,
        candidate_slots_valid, candidate_slot_written, protect_candidates_in_order, CandidateProtection,
        empty_carrier_custody,
        live_refresh_lineage, refresh_sources, sidecar_refresh_lineage, LiveRefreshLineage,
        candidate_lineage_read, inventory_root_protection, inventory_root_reads, live_owner_read,
        history_parent_protection, history_root_read, history_root_paths,
        history_attribution_holds, history_attribution_len, history_attribution_matches,
        match_history_row, admit_history_row, history_field_action, HistoryFieldAction,
        retain_history_roots, HistoryAttribution, HistoryAttributionRead,
        owner_protection, remember_carrier, root_protection, row_protection,
        empty_snapshot_fold, observe_snapshot, sidecar_owner_read, snapshot_owner, unprotected_root_ids, unprotected_root_prefix,
        ProtectionSeed, RootId, SidecarCandidate, SidecarIds, SnapshotFailure, SnapshotObservation,
    },
};
use std::collections::HashSet;
use vstd::prelude::*;

verus! {

fn documents_read_both_columns_and_live_bindings_require_an_owner() {
    let document = live_owner_read(InventorySet::Documents);
    let binding = live_owner_read(InventorySet::Bindings);
    let launch = live_owner_read(InventorySet::Launches);
    let profile = live_owner_read(InventorySet::AgentProfiles);
    let ghost document_fields = document matches Some(read) && read.collection == "cma_document_artifacts" && read.owner_path == "owner_subject" && read.audit_owner_path == Some("audit_owner_subject") && !read.require_owner;
    let ghost binding_fields = binding matches Some(read) && read.collection == "provider_bindings" && read.owner_path == "record.owner" && read.audit_owner_path is None && read.require_owner;
    let ghost launch_fields = launch matches Some(read) && read.collection == "trigger_launches" && read.owner_path == "owner" && read.audit_owner_path is None && read.require_owner;
    assert(document_fields && binding_fields && launch_fields && profile is None); // checks erasure_live_owner_read_rule with documents_read_both_columns_and_live_bindings_require_an_owner in store::account_erasure::ownership_rules_tests::live_inventory_classes_use_their_exact_owner_read
}

fn missing_agents_and_both_binding_columns_drive_the_sidecar_reads() {
    let observations = [
        SidecarCandidate { id: "agent-a", has_live_record: false },
        SidecarCandidate { id: "agent-b", has_live_record: true },
        SidecarCandidate { id: "agent-c", has_live_record: false },
    ];
    let agents = sidecar_owner_read(InventorySet::Agents, &observations);
    let live = sidecar_owner_read(InventorySet::Agents, &[observations[1]]);
    let empty = sidecar_owner_read(InventorySet::Agents, &[]);
    let launch = sidecar_owner_read(InventorySet::Launches, &[]);
    let binding = sidecar_owner_read(InventorySet::Bindings, &[]);
    let document = sidecar_owner_read(InventorySet::Documents, &observations);
    let ghost agents_exact = &agents matches Some(plan) && plan.collection == "agent_creation_provenance" && plan.owner_path == "record.owner.subject" && plan.kind_path == "record.owner.kind" && (&plan.ids matches SidecarIds::Missing { field, ids } && *field == "_id" && ids@.len() == 3 && ids@[0] == Some("agent-a") && ids@[1] is None && ids@[2] == Some("agent-c"));
    let ghost launch_exact = &launch matches Some(plan) && plan.collection == "trigger_launch_input_protocols" && plan.owner_path == "owner" && plan.kind_path == "record.owner.kind" && (&plan.ids matches SidecarIds::Requested { field } && *field == "_id");
    let ghost binding_exact = &binding matches Some(plan) && plan.collection == "binding_conversations" && plan.owner_path == "record.owner" && plan.kind_path == "record.owner.kind" && (&plan.ids matches SidecarIds::Either { primary, secondary } && *primary == "binding_id" && *secondary == "record.binding_id");
    assert(agents_exact && launch_exact && binding_exact && live is None && empty is None && document is None); // checks erasure_sidecar_owner_read_rule with missing_agents_and_both_binding_columns_drive_the_sidecar_reads in store::account_erasure::ownership_rules_tests::sidecar_read_retains_missing_agents_and_both_binding_paths
}

fn carrier_custody_starts_with_no_observations() {
    let custody = empty_carrier_custody();
    assert(!custody.is_held() && custody.observations().len() == 0); // checks erasure_carrier_custody_start_rule with carrier_custody_starts_with_no_observations in store::account_erasure::ownership_rules_tests::empty_carrier_requires_a_lineage_read
}

fn carrier_protection_survives_clear_rows_in_either_order() {
    let mut early = empty_carrier_custody();
    remember_carrier(&mut early, true, None);
    remember_carrier(&mut early, false, Some("person"));
    let mut late = empty_carrier_custody();
    remember_carrier(&mut late, false, None);
    remember_carrier(&mut late, false, Some("organization"));
    let mut clear = empty_carrier_custody();
    remember_carrier(&mut clear, false, Some("person"));
    let protected_early = row_protection(ProtectionSeed::RetainedCarrier(&early), None);
    let protected_late = row_protection(ProtectionSeed::RetainedCarrier(&late), None);
    let requires_roots = row_protection(ProtectionSeed::RetainedCarrier(&clear), None);
    let ghost all_observed = early.observations() =~= seq![true, false] && late.observations() =~= seq![false, true]
        && clear.observations() =~= seq![false];
    assert(all_observed && protected_early is Protect && protected_late is Protect && requires_roots is ReadLineage); // checks erasure_carrier_custody_rule with carrier_protection_survives_clear_rows_in_either_order in store::account_erasure::ownership_rules_tests::carrier_custody_preserves_earlier_foreign_and_later_organization
}

fn every_sandbox_root_path_and_lineage_kind_is_retained() {
    let sandbox = candidate_lineage_read(InventorySet::Sandboxes);
    let agent = candidate_lineage_read(InventorySet::Agents);
    assert(sandbox.seed_sandbox_root && !agent.seed_sandbox_root && agent.sandbox_paths@[0] == "sandbox_id" && agent.sandbox_paths@[3] == "record.previous.sandbox_id" && agent.related_paths@[3] == (CandidateLineageKind::Worktree, "record.worktree_id") && agent.related_paths@[5] == (CandidateLineageKind::Agent, "record.agent_id") && agent.owner_fields@[3] == "record.owner" && agent.binding_fields@[1] == "record.binding_id"); // checks erasure_candidate_lineage_read_rule with every_sandbox_root_path_and_lineage_kind_is_retained in store::account_erasure::ownership_rules_tests::candidate_lineage_keeps_seed_and_every_sandbox_path
}

fn an_organization_protects_before_the_lineage_read() {
    let organization = row_protection(ProtectionSeed::OrganizationTarget(true), None);
    let read = row_protection(ProtectionSeed::OrganizationTarget(false), None);
    let last = row_protection(ProtectionSeed::OrganizationTarget(false), Some(&[false, false, true]));
    let first = row_protection(ProtectionSeed::OrganizationTarget(false), Some(&[true, false]));
    let clear = row_protection(ProtectionSeed::OrganizationTarget(false), Some(&[false, false]));
    let empty = row_protection(ProtectionSeed::OrganizationTarget(false), Some(&[]));
    assert(organization is Protect && read is ReadLineage && first is Protect && last is Protect && clear is Unprotected && empty is Unprotected); // checks erasure_row_protection_rule with an_organization_protects_before_the_lineage_read in store::account_erasure::ownership_rules_tests::an_organization_target_protects_without_a_lineage_read
}

fn all_owners_are_checked_and_only_required_absence_protects() {
    let missing_optional = owner_protection("member", &[], false);
    let missing_required = owner_protection("member", &[], true);
    let own_set: &[&str] = &["member", "member"];
    let foreign_set: &[&str] = &["member", "other"];
    let own = owner_protection("member", own_set, true);
    let foreign = owner_protection("member", foreign_set, false);
    assert(own_set@.len() == 2 && foreign_set@.len() == 2);
    assert forall |i: int| 0 <= i < own_set@.len() implies #[trigger] own_set@[i]@ == "member"@ by {
        assert(i == 0 || i == 1);
    }
    assert(foreign_set@[1]@ != "member"@);
    assert(!missing_optional && missing_required && !own && foreign); // checks erasure_owner_protection_rule with all_owners_are_checked_and_only_required_absence_protects in store::account_erasure::ownership_rules_tests::a_second_foreign_owner_protects_the_live_row
}

fn an_organization_precedes_the_actual_foreign_owner() {
    let organization = root_protection("member", Some("organization"), Some("other"));
    let foreign = root_protection("member", None, Some("other"));
    let missing = root_protection("member", None, None);
    let own = root_protection("member", Some("person"), Some("member"));
    assert(organization is Organization && foreign is Foreign && missing is Unprotected && own is Unprotected); // checks erasure_root_protection_rule with an_organization_precedes_the_actual_foreign_owner in store::account_erasure::ownership_rules_tests::a_root_distinguishes_organization_foreign_and_missing_owner
}

fn root_policy_is_read_before_the_sandbox() {
    let reads = inventory_root_reads();
    assert(reads@[0] == ("resource_policies", "owner_subject") && reads@[1] == ("sandboxes", "owner")); // checks erasure_inventory_root_reads_rule with root_policy_is_read_before_the_sandbox in store::account_erasure::ownership_rules_tests::inventory_reads_policy_before_sandbox_owners
}

fn a_historical_parent_requires_interest_and_prefers_the_policy_owner() {
    let unrelated = history_parent_protection("member", false, Some("organization"), Some("foreign"), None);
    let organization = history_parent_protection("member", true, Some("organization"), Some("member"), None);
    let personal = history_parent_protection("member", true, None, Some("member"), Some("foreign"));
    let foreign_policy = history_parent_protection("member", true, None, Some("foreign"), Some("member"));
    let live_fallback = history_parent_protection("member", true, None, None, Some("foreign"));
    let missing = history_parent_protection("member", true, None, None, None);
    assert(unrelated is Unprotected && organization is Organization && personal is Unprotected && foreign_policy is Foreign && live_fallback is Foreign && missing is Unprotected); // checks erasure_history_parent_rule with a_historical_parent_requires_interest_and_prefers_the_policy_owner in store::account_erasure::ownership_rules_tests::historical_parent_uses_scalar_policy_owner_and_interest
}

fn history_reads_every_sandbox_path_and_the_exact_attribution_paths() {
    let fields: &[(InventorySet, &str)] = &[
        (InventorySet::Sandboxes, "record.current"),
        (InventorySet::Agents, "record.agent_id"),
        (InventorySet::Sandboxes, "record.previous"),
    ];
    let attribution: &[&str] = &["record.actor", "record.delegation.subject"];
    let selected = history_root_read(fields, attribution);
    let cached = history_root_read(fields, &[]);
    reveal_with_fuel(history_root_paths, 5);
    let ghost explicit = selected.attribution matches HistoryAttributionRead::SubjectPaths(paths) && paths@ =~= seq!["record.actor", "record.delegation.subject"];
    let ghost fallback = cached.attribution matches HistoryAttributionRead::CachedParent(path) && path@ == "record.sandbox_id"@;
    assert(selected.roots@ =~= seq!["record.current", "record.previous"] && cached.roots@ =~= selected.roots@ && explicit && fallback); // checks erasure_history_read_rule with history_reads_every_sandbox_path_and_the_exact_attribution_paths in store::account_erasure::ownership_rules_tests::historical_read_keeps_every_root_and_attribution_path
}

fn history_retains_all_matching_roots_and_no_unrelated_roots() {
    let mut roots = HashSet::<String>::new();
    reveal(vstd::laws_eq::obeys_deep_eq);
    broadcast use vstd::laws_eq::group_laws_eq;
    assert(vstd::laws_eq::obeys_deep_eq::<String>());
    assert(roots.deep_view() =~= Set::<Seq<char>>::empty());
    let first_parents: &[bool] = &[true, false];
    let tail_parents: &[bool] = &[false, true];
    let observed_actors: &[&str] = &["another", "member"];
    assert(first_parents@ =~= seq![true, false] && tail_parents@ =~= seq![false, true]);
    let first = HistoryAttribution::CachedParents(first_parents);
    let actor = HistoryAttribution::Subject { subject: "member", observed: observed_actors };
    let unrelated = HistoryAttribution::Subject { subject: "member", observed: &[] };
    let tail = HistoryAttribution::CachedParents(tail_parents);
    assert(history_attribution_holds(first)) by {
        assert(history_attribution_len(first) == 2);
        assert(history_attribution_matches(first, 0));
    }
    assert(history_attribution_holds(actor)) by {
        assert(observed_actors@.len() == 2);
        assert(history_attribution_matches(actor, 1));
    }
    assert(!history_attribution_holds(unrelated));
    assert(history_attribution_holds(tail)) by {
        assert(history_attribution_len(tail) == 2);
        assert(history_attribution_matches(tail, 1));
    }
    reveal_with_fuel(candidate_lineage_ids_prefix, 5);
    retain_history_roots(&mut roots, match_history_row(first), &["first", "second"]);
    retain_history_roots(&mut roots, match_history_row(actor), &["actor-root"]);
    retain_history_roots(&mut roots, match_history_row(unrelated), &["unrelated"]);
    retain_history_roots(&mut roots, match_history_row(tail), &["first", "tail"]);
    assert(roots.deep_view() =~= set!["first"@, "second"@, "actor-root"@, "tail"@]); // checks erasure_history_roots_rule with history_retains_all_matching_roots_and_no_unrelated_roots in store::account_erasure::context::history::historical_roots_keep_all_matching_rows
}

fn history_matches_a_late_owner_and_rejects_an_empty_attribution() {
    let owners: &[&str] = &["another", "member"];
    let actual = HistoryAttribution::Subject { subject: "member", observed: owners };
    let empty = HistoryAttribution::Subject { subject: "member", observed: &[] };
    assert(history_attribution_holds(actual)) by {
        assert(owners@.len() == 2);
        assert(history_attribution_matches(actual, 1));
    }
    let matched = match_history_row(actual);
    let unrelated = match_history_row(empty);
    assert(matched.matches_subject() && !unrelated.matches_subject()); // checks erasure_history_match_rule with history_matches_a_late_owner_and_rejects_an_empty_attribution in store::account_erasure::context::history::historical_scan_checks_subject_and_every_protected_root
}

fn history_scan_requires_a_match_and_no_protected_root() {
    let membership: &[bool] = &[false, true];
    let actual = HistoryAttribution::CachedParents(membership);
    assert(membership@ =~= seq![false, true]);
    assert(history_attribution_holds(actual)) by {
        assert(history_attribution_len(actual) == 2);
        assert(history_attribution_matches(actual, 1));
    }
    let matched = match_history_row(actual);
    let unrelated = match_history_row(HistoryAttribution::CachedParents(&[]));
    let clear = admit_history_row(matched, &[]);
    let blocked_first = admit_history_row(matched, &[true, false]);
    let blocked_last = admit_history_row(matched, &[false, true]);
    let foreign = admit_history_row(unrelated, &[]);
    assert(clear && !blocked_first && !blocked_last && !foreign); // checks erasure_history_admission_rule with history_scan_requires_a_match_and_no_protected_root in store::account_erasure::context::history::historical_scan_checks_subject_and_every_protected_root
}

fn history_fields_validate_the_id_before_applying_the_exact_effect() {
    let invalid = history_field_action(InventorySet::Agents, "_id", false, true);
    let protect = history_field_action(InventorySet::Sandboxes, "root", false, true);
    let ignored = history_field_action(InventorySet::Agents, "agent", true, true);
    let add = history_field_action(InventorySet::Worktrees, "worktree", false, false);
    let ghost exact = add matches HistoryFieldAction::AddInventory(set) && set is Worktrees;
    assert(invalid is InvalidIdentity && protect is ProtectSandbox && ignored is Ignore && exact); // checks erasure_history_field_rule with history_fields_validate_the_id_before_applying_the_exact_effect in store::account_erasure::context::history::historical_scan_keeps_field_order_and_protects_only_sandboxes
}

fn root_organization_wins_and_the_second_owner_also_protects() {
    let tail_owners: &[&str] = &["member", "other"];
    let head_owners: &[&str] = &["other", "member"];
    let personal_owners: &[&str] = &["member"];
    let organization = inventory_root_protection("member", Some("organization"), &["other"]);
    let last = inventory_root_protection("member", Some("person"), tail_owners);
    let first = inventory_root_protection("member", None, head_owners);
    let personal = inventory_root_protection("member", Some("person"), personal_owners);
    let absent = inventory_root_protection("member", None, &[]);
    assert(tail_owners@.len() == 2 && tail_owners@[1]@ != "member"@);
    assert(head_owners@.len() == 2 && head_owners@[0]@ != "member"@);
    assert(personal_owners@.len() == 1);
    assert forall |i: int| 0 <= i < personal_owners@.len() implies #[trigger] personal_owners@[i]@ == "member"@ by {
        assert(i == 0);
    }
    assert(organization is Organization && last is Foreign && first is Foreign && personal is Unprotected && absent is Unprotected); // checks erasure_inventory_root_protection_rule with root_organization_wins_and_the_second_owner_also_protects in store::account_erasure::ownership_rules_tests::inventory_root_owner_checks_the_complete_projection
}

fn only_readable_unprotected_roots_are_selected_in_input_order() {
    let roots: &[RootId<'_>] = &[
        RootId { id: Some("z"), protected: false },
        RootId { id: Some("held"), protected: true },
        RootId { id: None, protected: false },
        RootId { id: Some("a"), protected: false },
    ];
    let selected = unprotected_root_ids(roots);
    let empty = unprotected_root_ids(&[]);
    reveal_with_fuel(unprotected_root_prefix, 6);
    assert(selected@ =~= seq!["z", "a"] && empty@.len() == 0); // checks erasure_unprotected_root_ids_rule with only_readable_unprotected_roots_are_selected_in_input_order in store::account_erasure::ownership_rules_tests::selection_keeps_every_unprotected_observed_root_in_order
}

fn only_the_actual_scalar_owner_can_supply_a_full_snapshot() {
    let malformed = snapshot_owner("member", None);
    let foreign = snapshot_owner("member", Some("another"));
    let personal = snapshot_owner("member", Some("member"));
    assert(malformed is Malformed && foreign is Foreign && personal is Personal); // checks erasure_snapshot_owner_rule with only_the_actual_scalar_owner_can_supply_a_full_snapshot in store::account_erasure::ownership_rules_tests::snapshot_owner_rejects_malformed_and_skips_foreign
}

fn a_new_snapshot_fold_has_an_empty_prefix() {
    let fold = empty_snapshot_fold::<u8>();
    assert(fold.observations().len() == 0 && fold.retained_rows().len() == 0 && fold.charged_bytes() == 0); // checks erasure_snapshot_fold_start_rule with a_new_snapshot_fold_has_an_empty_prefix in store::account_erasure::ownership_rules_tests::snapshot_fold_starts_empty
}

fn snapshot_fold_keeps_the_order_and_the_first_rejected_row() {
    let mut fold = empty_snapshot_fold::<u8>();
    let skipped_first = observe_snapshot(&mut fold, SnapshotObservation::Foreign);
    let first = observe_snapshot(&mut fold, SnapshotObservation::Personal { row: 7, encoded: 131_071 });
    let skipped_middle = observe_snapshot(&mut fold, SnapshotObservation::Foreign);
    let last = observe_snapshot(&mut fold, SnapshotObservation::Personal { row: 9, encoded: 1 });
    let skipped_last = observe_snapshot(&mut fold, SnapshotObservation::Foreign);
    let overflow = observe_snapshot(&mut fold, SnapshotObservation::Personal { row: 0, encoded: usize::MAX });
    let malformed = observe_snapshot(&mut fold, SnapshotObservation::InvalidRecord);
    let ghost read_ok = skipped_first == Ok(()) && first == Ok(()) && skipped_middle == Ok(())
        && last == Ok(()) && skipped_last == Ok(());
    let ghost refused = overflow == Err(SnapshotFailure::Capacity) && malformed == Err(SnapshotFailure::InvalidRecord);
    assert(read_ok && refused && fold.retained_rows() =~= seq![7u8, 9u8] && fold.charged_bytes() == 131_072); // checks erasure_snapshot_fold_rule with snapshot_fold_keeps_the_order_and_the_first_rejected_row in store::account_erasure::ownership_rules_tests::snapshot_fold_retains_only_the_complete_accepted_prefix
}

fn refresh_observes_the_live_and_sidecar_sources_in_order() {
    use InventorySet::*;

    let sources = refresh_sources();
    assert(sources.live@ =~= seq![Agents, Workspaces, Worktrees, Launches, Bindings, Triggers, Documents] && sources.sidecars@ =~= seq![Launches, Bindings]); // checks erasure_refresh_sources_rule with refresh_observes_the_live_and_sidecar_sources_in_order in store::account_erasure::ownership_rules_tests::refresh_sources_keep_the_original_scan_order
}

fn refresh_live_lineage_distinguishes_protection_and_discovery() {
    use InventorySet::*;

    let foreign = live_refresh_lineage(true);
    let personal = live_refresh_lineage(false);
    let ghost protect_exact = match foreign {
        LiveRefreshLineage::Protect(paths) => paths@ =~= seq![
            (Sandboxes, "sandbox_id"), (Sandboxes, "record.sandbox_id"),
            (Workspaces, "workspace_id"), (Worktrees, "worktree_id"),
        ],
        _ => false,
    };
    let ghost discover_exact = match personal {
        LiveRefreshLineage::DiscoverSandboxParents(paths) => paths@ =~= seq!["sandbox_id", "record.sandbox_id"],
        _ => false,
    };
    assert(protect_exact && discover_exact); // checks erasure_live_refresh_lineage_rule with refresh_live_lineage_distinguishes_protection_and_discovery in store::account_erasure::ownership_rules_tests::live_refresh_protects_children_or_discovers_only_parents
}

fn refresh_sidecars_protect_all_custody_paths_only_when_held() {
    use InventorySet::*;

    let foreign = sidecar_refresh_lineage(true);
    let personal = sidecar_refresh_lineage(false);
    let ghost paths_exact = match foreign {
        Some(paths) => paths@ =~= seq![
            (Sandboxes, "sandbox_id"), (Sandboxes, "record.sandbox_id"),
            (Agents, "agent_id"), (Agents, "record.agent_id"),
            (Workspaces, "record.workspace_id"), (Worktrees, "record.worktree_id"),
        ],
        _ => false,
    };
    assert(paths_exact && personal is None); // checks erasure_sidecar_refresh_lineage_rule with refresh_sidecars_protect_all_custody_paths_only_when_held in store::account_erasure::ownership_rules_tests::sidecar_refresh_protects_both_agent_paths_and_never_discovers
}

fn candidate_order_observes_all_earlier_protection_without_retroactive_effects() {
    let clear = empty_carrier_custody();
    let mut held = empty_carrier_custody();
    remember_carrier(&mut held, true, None);
    let candidates: &[CandidateProtection<'_>] = &[
        CandidateProtection { custody: &clear, root_slots: vec![0usize], protected_slots: vec![1usize] },
        CandidateProtection { custody: &held, root_slots: Vec::new(), protected_slots: vec![0usize] },
        CandidateProtection { custody: &clear, root_slots: vec![1usize, 0usize], protected_slots: vec![1usize] },
        CandidateProtection { custody: &clear, root_slots: vec![1usize], protected_slots: Vec::new() },
    ];
    let initially = vec![false, false];
    assert(candidates@.len() == 4 && initially@.len() == 2);
    assert forall |i: int| 0 <= i < candidates@.len() implies
        candidate_slots_valid(#[trigger] candidates@[i], initially@.len()) by {
        assert(i == 0 || i == 1 || i == 2 || i == 3);
    }
    assert(candidate_slots_fit(candidates@, initially@.len()));
    let verdicts = protect_candidates_in_order(initially, candidates);
    reveal_with_fuel(candidate_order_prefix, 6);
    assert(verdicts@ =~= seq![false, true, true, true]); // checks erasure_candidate_order_rule with candidate_order_observes_all_earlier_protection_without_retroactive_effects in store::account_erasure::ownership_rules_tests::candidate_order_does_not_revisit_earlier_rows
}

fn a_new_candidate_has_no_lineage_in_any_family() {
    let lineage = empty_candidate_lineage();
    assert(lineage.sandboxes.deep_view().len() == 0 && lineage.workspaces.deep_view().len() == 0 && lineage.worktrees.deep_view().len() == 0 && lineage.agents.deep_view().len() == 0); // checks erasure_candidate_lineage_start_rule with a_new_candidate_has_no_lineage_in_any_family in store::account_erasure::ownership_rules_tests::lineage_starts_empty_for_each_resource_family
}

fn candidate_lineage_keeps_all_ids_from_both_carriers_and_their_families() {
    use CandidateLineageKind::*;

    let mut lineage = empty_candidate_lineage();
    retain_candidate_lineage(&mut lineage, Sandbox, &["first", "shared"]);
    retain_candidate_lineage(&mut lineage, Agent, &["agent-a", "agent-z"]);
    retain_candidate_lineage(&mut lineage, Sandbox, &["shared", "last"]);
    retain_candidate_lineage(&mut lineage, Workspace, &["shared"]);
    retain_candidate_lineage(&mut lineage, Worktree, &["worktree-b"]);
    reveal_with_fuel(candidate_lineage_ids_prefix, 4);
    let ghost sandbox_ids = lineage.sandboxes.deep_view();
    let ghost workspace_ids = lineage.workspaces.deep_view();
    let ghost worktree_ids = lineage.worktrees.deep_view();
    let ghost agent_ids = lineage.agents.deep_view();
    assert(sandbox_ids =~= set!["first"@, "shared"@, "last"@] && workspace_ids =~= set!["shared"@] && worktree_ids =~= set!["worktree-b"@] && agent_ids =~= set!["agent-a"@, "agent-z"@]); // checks erasure_candidate_lineage_fold_rule with candidate_lineage_keeps_all_ids_from_both_carriers_and_their_families in store::account_erasure::ownership_rules_tests::lineage_accumulates_every_distinct_id_in_its_resource_family
}

fn refresh_followups_bind_launch_digests_and_shares_to_their_own_families() {
    let reads = refresh_followups();
    assert(reads.launches is Launches && reads.share_parents is Sandboxes && reads.share_collection == "resource_shares" && reads.share_parent_field == "sandbox_id"); // checks erasure_refresh_followups_rule with refresh_followups_bind_launch_digests_and_shares_to_their_own_families in store::account_erasure::ownership_rules_tests::refresh_followups_read_shares_only_through_sandbox_parents
}

fn protected_children_do_not_join_the_root_revalidation_cache() {
    let sandbox = cache_protected_root(InventorySet::Sandboxes);
    let agent = cache_protected_root(InventorySet::Agents);
    let launch = cache_protected_root(InventorySet::Launches);
    assert(sandbox && !agent && !launch); // checks erasure_protected_root_cache_rule with protected_children_do_not_join_the_root_revalidation_cache in store::account_erasure::ownership_rules_tests::only_protected_sandboxes_enter_the_root_cache
}

fn exclude_protection_at_the_start_middle_and_end_of_inventory() {
    let observations: &[bool] = &[true, false, true, false, true];
    let keep = keep_unprotected(observations);
    assert(keep@ =~= seq![false, true, false, true, false]); // checks erasure_keep_unprotected_rule with exclude_protection_at_the_start_middle_and_end_of_inventory in store::account_erasure::ownership_rules_tests::final_refresh_filters_every_protected_membership
}

}
