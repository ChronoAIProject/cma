use super::inventory_set::InventorySet;
use super::ownership_rules::{live_owner_read, sidecar_owner_read, SidecarCandidate, SidecarIds};
use super::ownership_rules::{owner_protection, root_protection, row_protection};
use super::ownership_rules::{RootProtection, RowProtection};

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
    assert!(
        matches!(agents.ids, SidecarIds::Missing { field: "_id", ids }
        if ids == [Some("agent-a"), None, Some("agent-c")])
    );
    assert!(sidecar_owner_read(InventorySet::Agents, &[observations[1]]).is_none());
    assert!(sidecar_owner_read(InventorySet::Agents, &[]).is_none());
    let bindings = sidecar_owner_read(InventorySet::Bindings, &[]).unwrap();
    assert!(matches!(
        bindings.ids,
        SidecarIds::Either {
            primary: "binding_id",
            secondary: "record.binding_id",
        }
    ));
    let launch = sidecar_owner_read(InventorySet::Launches, &[]).unwrap();
    assert!(matches!(launch.ids, SidecarIds::Requested { field: "_id" }));
    assert!(sidecar_owner_read(InventorySet::Documents, &observations).is_none());
}

#[test]
fn an_organization_target_protects_without_a_lineage_read() {
    assert!(matches!(row_protection(true, None), RowProtection::Protect));
    assert!(matches!(
        row_protection(false, None),
        RowProtection::ReadLineage
    ));
    assert!(matches!(
        row_protection(false, Some(&[false, false, true])),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(false, Some(&[true, false])),
        RowProtection::Protect
    ));
    assert!(matches!(
        row_protection(false, Some(&[false, false])),
        RowProtection::Unprotected
    ));
    assert!(matches!(
        row_protection(false, Some(&[])),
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
