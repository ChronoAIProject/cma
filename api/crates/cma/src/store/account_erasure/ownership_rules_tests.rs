use super::inventory_set::InventorySet;
use super::ownership_rules::{
    cache_protected_root, candidate_lineage_read, empty_candidate_lineage, empty_carrier_custody,
    empty_snapshot_fold, finish_snapshot_fold, history_parent_protection, history_root_read,
    inventory_root_protection, inventory_root_reads, keep_unprotected, live_owner_read,
    live_refresh_lineage, observe_snapshot, owner_protection, protect_candidates_in_order,
    refresh_followups, refresh_sources, remember_carrier, retain_candidate_lineage,
    root_protection, row_protection, sidecar_owner_read, sidecar_refresh_lineage, snapshot_owner,
    unprotected_root_ids, CandidateLineageKind, CandidateProtection, HistoryAttributionRead,
    LiveRefreshLineage, ProtectionSeed, RootId, RootProtection, RowProtection, SidecarCandidate,
    SidecarIds, SnapshotFailure, SnapshotObservation, SnapshotOwner,
};

#[test]
fn historical_read_keeps_every_root_and_attribution_path() {
    let projections = [
        (InventorySet::Sandboxes, "record.current"),
        (InventorySet::Agents, "record.agent"),
        (InventorySet::Sandboxes, "record.previous"),
    ];
    let paths = ["actor", "record.delegate"];
    let projected = history_root_read(&projections, &paths);
    assert_eq!(projected.roots, ["record.current", "record.previous"]);
    assert!(matches!(
        projected.attribution,
        HistoryAttributionRead::SubjectPaths(actual) if actual == paths
    ));
    let cached = history_root_read(&projections, &[]);
    assert_eq!(cached.roots, projected.roots);
    assert!(matches!(
        cached.attribution,
        HistoryAttributionRead::CachedParent("record.sandbox_id")
    ));
}

#[test]
fn historical_parent_uses_scalar_policy_owner_and_interest() {
    use mongodb::bson::doc;

    for (interested, row, expected) in [
        (
            false,
            doc! {"owner_kind":"organization","owner_subject":"foreign"},
            RootProtection::Unprotected,
        ),
        (
            true,
            doc! {"owner_kind":"organization","owner_subject":"member"},
            RootProtection::Organization,
        ),
        (
            true,
            doc! {"owner_subject":"member","owner":"foreign"},
            RootProtection::Unprotected,
        ),
        (
            true,
            doc! {"owner_subject":"foreign","owner":"member"},
            RootProtection::Foreign,
        ),
        (
            true,
            doc! {"owner_subject":["member"],"owner":"foreign"},
            RootProtection::Foreign,
        ),
        (
            true,
            doc! {"owner_subject":["foreign"]},
            RootProtection::Unprotected,
        ),
    ] {
        let plan = history_parent_protection(
            "member",
            interested,
            row.get_str("owner_kind").ok(),
            row.get_str("owner_subject").ok(),
            row.get_str("owner").ok(),
        );
        assert_eq!(
            std::mem::discriminant(&plan),
            std::mem::discriminant(&expected),
            "{row:?}"
        );
    }
}

#[test]
fn live_inventory_classes_use_their_exact_owner_read() {
    use InventorySet::*;

    for (set, collection, owner, audit, required) in [
        (Sandboxes, "sandboxes", "owner", None, false),
        (Workspaces, "workspaces", "owner", None, false),
        (Worktrees, "worktrees", "owner", None, false),
        (Agents, "agents", "owner", None, false),
        (Launches, "trigger_launches", "owner", None, true),
        (Bindings, "provider_bindings", "record.owner", None, true),
        (Triggers, "trigger_definitions", "owner", None, false),
        (
            Documents,
            "cma_document_artifacts",
            "owner_subject",
            Some("audit_owner_subject"),
            false,
        ),
    ] {
        let read = live_owner_read(set).unwrap();
        assert_eq!(
            (
                read.collection,
                read.owner_path,
                read.audit_owner_path,
                read.require_owner
            ),
            (collection, owner, audit, required),
        );
    }
    for set in [AgentProfiles, WorkspaceProfiles, SandboxProfiles, Reports] {
        assert!(live_owner_read(set).is_none());
    }
}

#[test]
fn sidecar_read_retains_missing_agents_and_both_binding_paths() {
    let observations = [
        SidecarCandidate {
            id: "agent-a",
            has_live_record: false,
        },
        SidecarCandidate {
            id: "agent-b",
            has_live_record: true,
        },
        SidecarCandidate {
            id: "agent-c",
            has_live_record: false,
        },
    ];
    let agents = sidecar_owner_read(InventorySet::Agents, &observations).unwrap();
    assert_eq!(agents.owner_path, "record.owner.subject");
    assert_eq!(agents.kind_path, "record.owner.kind");
    assert!(
        matches!(agents.ids, SidecarIds::Missing { field: "_id", ids }
        if ids == [Some("agent-a"), None, Some("agent-c")])
    );
    assert!(sidecar_owner_read(InventorySet::Agents, &[observations[1]]).is_none());
    assert!(sidecar_owner_read(InventorySet::Agents, &[]).is_none());
    let bindings = sidecar_owner_read(InventorySet::Bindings, &[]).unwrap();
    assert_eq!(bindings.kind_path, "record.owner.kind");
    assert!(matches!(
        bindings.ids,
        SidecarIds::Either {
            primary: "binding_id",
            secondary: "record.binding_id",
        }
    ));
    let launch = sidecar_owner_read(InventorySet::Launches, &[]).unwrap();
    assert_eq!(launch.kind_path, "record.owner.kind");
    assert!(matches!(launch.ids, SidecarIds::Requested { field: "_id" }));
    assert!(sidecar_owner_read(InventorySet::Documents, &observations).is_none());
}

#[test]
fn an_organization_target_protects_without_a_lineage_read() {
    assert!(matches!(
        row_protection(ProtectionSeed::OrganizationTarget(true), None),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(ProtectionSeed::OrganizationTarget(false), None),
        RowProtection::ReadLineage
    ));
    assert!(matches!(
        row_protection(
            ProtectionSeed::OrganizationTarget(false),
            Some(&[false, false, true])
        ),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(
            ProtectionSeed::OrganizationTarget(false),
            Some(&[true, false])
        ),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(
            ProtectionSeed::OrganizationTarget(false),
            Some(&[false, false])
        ),
        RowProtection::Unprotected
    ));
    assert!(matches!(
        row_protection(ProtectionSeed::OrganizationTarget(false), Some(&[])),
        RowProtection::Unprotected
    ));
}

#[test]
fn a_second_foreign_owner_protects_the_live_row() {
    assert!(owner_protection("member", &["member", "other"], false));
    assert!(!owner_protection("member", &["member", "member"], true));
    assert!(owner_protection("member", &[], true));
    assert!(!owner_protection("member", &[], false));
}

#[test]
fn a_root_distinguishes_organization_foreign_and_missing_owner() {
    assert!(matches!(
        root_protection("member", Some("organization"), Some("other")),
        RootProtection::Organization
    ));
    assert!(matches!(
        root_protection("member", None, Some("other")),
        RootProtection::Foreign
    ));
    assert!(matches!(
        root_protection("member", None, None),
        RootProtection::Unprotected
    ));
}

#[test]
fn empty_carrier_requires_a_lineage_read() {
    let empty = empty_carrier_custody();
    assert!(matches!(
        row_protection(ProtectionSeed::RetainedCarrier(&empty), None),
        RowProtection::ReadLineage,
    ));
}

#[test]
fn carrier_custody_preserves_earlier_foreign_and_later_organization() {
    for cases in [
        [(true, None), (false, Some("person"))],
        [(false, None), (false, Some("organization"))],
        [(false, Some("organization")), (false, None)],
    ] {
        let mut custody = empty_carrier_custody();
        for (foreign, kind) in cases {
            remember_carrier(&mut custody, foreign, kind);
        }
        assert!(matches!(
            row_protection(ProtectionSeed::RetainedCarrier(&custody), None),
            RowProtection::Protect,
        ));
    }
    let mut clear = empty_carrier_custody();
    remember_carrier(&mut clear, false, Some("person"));
    assert!(matches!(
        row_protection(
            ProtectionSeed::RetainedCarrier(&clear),
            Some(&[false, true])
        ),
        RowProtection::Protect,
    ));
    assert!(matches!(
        row_protection(
            ProtectionSeed::RetainedCarrier(&clear),
            Some(&[false, false])
        ),
        RowProtection::Unprotected,
    ));
}

#[test]
fn candidate_lineage_keeps_seed_and_every_sandbox_path() {
    use CandidateLineageKind::*;
    use InventorySet::{Agents, Sandboxes};
    assert!(candidate_lineage_read(Sandboxes).seed_sandbox_root);
    let read = candidate_lineage_read(Agents);
    assert!(!read.seed_sandbox_root);
    assert_eq!(
        read.owner_fields,
        [
            "owner",
            "owner_subject",
            "audit_owner_subject",
            "record.owner"
        ]
    );
    assert_eq!(read.binding_fields, ["binding_id", "record.binding_id"]);
    assert_eq!(
        read.sandbox_paths,
        [
            "sandbox_id",
            "record.sandbox_id",
            "record.resolution.sandbox.id",
            "record.previous.sandbox_id",
        ]
    );
    assert_eq!(
        read.related_paths,
        [
            (Workspace, "workspace_id"),
            (Workspace, "record.workspace_id"),
            (Worktree, "worktree_id"),
            (Worktree, "record.worktree_id"),
            (Agent, "agent_id"),
            (Agent, "record.agent_id"),
        ]
    );
}

#[test]
fn inventory_reads_policy_before_sandbox_owners() {
    assert_eq!(
        inventory_root_reads(),
        [
            ("resource_policies", "owner_subject"),
            ("sandboxes", "owner")
        ],
    );
}

#[test]
fn inventory_root_owner_checks_the_complete_projection() {
    assert!(matches!(
        inventory_root_protection("member", Some("organization"), &["another"]),
        RootProtection::Organization,
    ));
    for owners in [["member", "another"], ["another", "member"]] {
        assert!(matches!(
            inventory_root_protection("member", Some("person"), &owners),
            RootProtection::Foreign,
        ));
    }
    for owners in [&[][..], &["member"][..]] {
        assert!(matches!(
            inventory_root_protection("member", None, owners),
            RootProtection::Unprotected,
        ));
    }
}

#[test]
fn selection_keeps_every_unprotected_observed_root_in_order() {
    let roots = [
        RootId {
            id: Some("z"),
            protected: false,
        },
        RootId {
            id: Some("held"),
            protected: true,
        },
        RootId {
            id: None,
            protected: false,
        },
        RootId {
            id: Some("a"),
            protected: false,
        },
    ];
    assert_eq!(unprotected_root_ids(&roots), ["z", "a"]);
    assert!(unprotected_root_ids(&roots[1..3]).is_empty());
}

#[test]
fn snapshot_owner_rejects_malformed_and_skips_foreign() {
    assert!(matches!(
        snapshot_owner("member", None),
        SnapshotOwner::Malformed
    ));
    assert!(matches!(
        snapshot_owner("member", Some("another")),
        SnapshotOwner::Foreign,
    ));
    assert!(matches!(
        snapshot_owner("member", Some("member")),
        SnapshotOwner::Personal,
    ));
}

#[test]
fn snapshot_fold_starts_empty() {
    let mut fold = empty_snapshot_fold();
    assert!(finish_snapshot_fold(empty_snapshot_fold::<u8>()).is_empty());
    assert_eq!(
        observe_snapshot(
            &mut fold,
            SnapshotObservation::Personal {
                row: 1,
                encoded: 131_072
            }
        ),
        Ok(()),
    );
}

#[test]
fn snapshot_fold_retains_only_the_complete_accepted_prefix() {
    use SnapshotObservation::{Foreign, InvalidRecord, Personal};

    let mut fold = empty_snapshot_fold();
    for observation in [
        Foreign,
        Personal {
            row: "first",
            encoded: 131_071,
        },
        Foreign,
        Personal {
            row: "last",
            encoded: 1,
        },
        Foreign,
    ] {
        assert_eq!(observe_snapshot(&mut fold, observation), Ok(()));
    }
    assert_eq!(
        observe_snapshot(
            &mut fold,
            Personal {
                row: "over",
                encoded: usize::MAX
            }
        ),
        Err(SnapshotFailure::Capacity),
    );
    assert_eq!(
        observe_snapshot(&mut fold, InvalidRecord),
        Err(SnapshotFailure::InvalidRecord),
    );
    assert_eq!(
        observe_snapshot(
            &mut fold,
            Personal {
                row: "extra",
                encoded: 1
            }
        ),
        Err(SnapshotFailure::Capacity),
    );
    assert_eq!(finish_snapshot_fold(fold), ["first", "last"]);
}

#[test]
fn refresh_sources_keep_the_original_scan_order() {
    use InventorySet::*;

    let sources = refresh_sources();
    assert_eq!(
        sources.live,
        [Agents, Workspaces, Worktrees, Launches, Bindings, Triggers, Documents]
    );
    assert_eq!(sources.sidecars, [Launches, Bindings]);
}

#[test]
fn live_refresh_protects_children_or_discovers_only_parents() {
    use InventorySet::*;

    let LiveRefreshLineage::Protect(paths) = live_refresh_lineage(true) else {
        panic!("Foreign live rows protect their lineage");
    };
    assert_eq!(
        paths,
        [
            (Sandboxes, "sandbox_id"),
            (Sandboxes, "record.sandbox_id"),
            (Workspaces, "workspace_id"),
            (Worktrees, "worktree_id"),
        ]
    );
    assert!(matches!(
        live_refresh_lineage(false),
        LiveRefreshLineage::DiscoverSandboxParents(["sandbox_id", "record.sandbox_id"]),
    ));
}

#[test]
fn sidecar_refresh_protects_both_agent_paths_and_never_discovers() {
    use InventorySet::*;

    assert_eq!(
        sidecar_refresh_lineage(true).unwrap(),
        [
            (Sandboxes, "sandbox_id"),
            (Sandboxes, "record.sandbox_id"),
            (Agents, "agent_id"),
            (Agents, "record.agent_id"),
            (Workspaces, "record.workspace_id"),
            (Worktrees, "record.worktree_id"),
        ]
    );
    assert!(sidecar_refresh_lineage(false).is_none());
}

#[test]
fn candidate_order_does_not_revisit_earlier_rows() {
    let clear = empty_carrier_custody();
    let mut held = empty_carrier_custody();
    remember_carrier(&mut held, true, None);
    let candidates = [
        CandidateProtection {
            custody: &clear,
            root_slots: vec![0],
            protected_slots: vec![1],
        },
        CandidateProtection {
            custody: &held,
            root_slots: vec![],
            protected_slots: vec![0],
        },
        CandidateProtection {
            custody: &clear,
            root_slots: vec![1, 0],
            protected_slots: vec![1],
        },
        CandidateProtection {
            custody: &clear,
            root_slots: vec![1],
            protected_slots: vec![],
        },
    ];
    assert_eq!(
        protect_candidates_in_order(vec![false, false], &candidates),
        [false, true, true, true],
    );
}

#[test]
fn lineage_starts_empty_for_each_resource_family() {
    let lineage = empty_candidate_lineage();
    assert!(lineage.sandboxes.is_empty());
    assert!(lineage.workspaces.is_empty());
    assert!(lineage.worktrees.is_empty());
    assert!(lineage.agents.is_empty());
}

#[test]
fn lineage_accumulates_every_distinct_id_in_its_resource_family() {
    use CandidateLineageKind::*;

    let mut lineage = empty_candidate_lineage();
    retain_candidate_lineage(&mut lineage, Sandbox, &["first", "shared"]);
    retain_candidate_lineage(&mut lineage, Agent, &["agent-a", "agent-z"]);
    retain_candidate_lineage(&mut lineage, Sandbox, &["shared", "last"]);
    retain_candidate_lineage(&mut lineage, Workspace, &["shared"]);
    retain_candidate_lineage(&mut lineage, Worktree, &["worktree-b"]);
    assert_eq!(
        lineage.sandboxes,
        ["first", "shared", "last"]
            .map(str::to_owned)
            .into_iter()
            .collect()
    );
    assert_eq!(
        lineage.workspaces,
        ["shared"].map(str::to_owned).into_iter().collect()
    );
    assert_eq!(
        lineage.worktrees,
        ["worktree-b"].map(str::to_owned).into_iter().collect()
    );
    assert_eq!(
        lineage.agents,
        ["agent-a", "agent-z"]
            .map(str::to_owned)
            .into_iter()
            .collect()
    );
}

#[test]
fn refresh_followups_read_shares_only_through_sandbox_parents() {
    let reads = refresh_followups();
    assert_eq!(reads.launches, InventorySet::Launches);
    assert_eq!(reads.share_parents, InventorySet::Sandboxes);
    assert_eq!(reads.share_collection, "resource_shares");
    assert_eq!(reads.share_parent_field, "sandbox_id");
}

#[test]
fn only_protected_sandboxes_enter_the_root_cache() {
    assert!(cache_protected_root(InventorySet::Sandboxes));
    for set in [
        InventorySet::Agents,
        InventorySet::Worktrees,
        InventorySet::Launches,
    ] {
        assert!(!cache_protected_root(set));
    }
}

#[test]
fn final_refresh_filters_every_protected_membership() {
    assert_eq!(
        keep_unprotected(&[true, false, true, false, true]),
        [false, true, false, true, false]
    );
    assert!(keep_unprotected(&[]).is_empty());
}
