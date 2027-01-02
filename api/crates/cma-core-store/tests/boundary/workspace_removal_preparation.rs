use cma_core_store::workspace_removal_preparation::{rules::*, *};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus};
use mongodb::bson::{doc, Bson};

#[test]
fn removal_rules_follow_the_claim_and_the_sandbox() {
    use RemovalRequest::*;
    for (caller, status, claim, request) in [
        ("other", WorkspaceStatus::Ready, None, Unknown),
        ("other", WorkspaceStatus::Removing, Some(true), Unknown),
        ("owner", WorkspaceStatus::Ready, None, Starts),
        ("owner", WorkspaceStatus::Failed, None, Starts),
        ("owner", WorkspaceStatus::Ready, Some(true), Superseded),
        ("owner", WorkspaceStatus::Removed, Some(true), Superseded),
        ("owner", WorkspaceStatus::Removing, Some(false), Superseded),
        ("owner", WorkspaceStatus::Removing, Some(true), Continues),
        ("owner", WorkspaceStatus::Removing, None, Continues),
        ("owner", WorkspaceStatus::Removed, None, Removed),
    ] {
        assert_eq!(removal_request("owner", caller, status, claim), request);
    }

    for (parent, left) in [
        (None, true),
        (Some("active"), true),
        (Some("pausing"), true),
        (Some("Paused"), true),
        (Some("paused"), false),
        (Some("retired"), false),
    ] {
        assert_eq!(removal_is_left_to_the_runtime(Continues, parent), left);
        assert!(!removal_is_left_to_the_runtime(Starts, parent));
    }

    let parent = RemovalParent {
        owner: "owner",
        status: SandboxStatus::Active,
        capture: None,
    };
    assert!(parent_accepts_removal(parent, "owner"));
    assert!(!parent_accepts_removal(parent, "other"));
    let capturing = RemovalParent {
        capture: Some("capture"),
        ..parent
    };
    assert!(!parent_accepts_removal(capturing, "owner"));
    for (status, accepted) in [
        (SandboxStatus::Pausing, false),
        (SandboxStatus::Rotating, false),
        (SandboxStatus::Paused, true),
        (SandboxStatus::Retired, true),
        (SandboxStatus::Failed, true),
    ] {
        let parent = RemovalParent { status, ..parent };
        assert_eq!(parent_accepts_removal(parent, "owner"), accepted);
    }

    assert!(removal_keeps_its_children(Continues, true));
    assert!(!removal_keeps_its_children(Continues, false));
    assert!(removal_keeps_its_children(Starts, false));
}

#[test]
fn an_offline_sandbox_settles_only_what_needs_no_runtime() {
    use RemovalRequest::*;
    let empty = RetiredParent {
        retired_at: Some("2026-11-14T00:00:00Z"),
        runtime: None,
        operation: None,
        reserved: None,
        archive_pending: false,
        valid: true,
    };
    let retired = SandboxStatus::Retired;
    assert!(retired_parent_is_closed(retired, true, empty));
    assert!(!retired_parent_is_closed(retired, false, empty));
    for held in [
        RetiredParent {
            retired_at: None,
            ..empty
        },
        RetiredParent {
            runtime: Some("runtime"),
            ..empty
        },
        RetiredParent {
            operation: Some(7),
            ..empty
        },
        RetiredParent {
            reserved: Some(2),
            ..empty
        },
        RetiredParent {
            archive_pending: true,
            ..empty
        },
        RetiredParent {
            valid: false,
            ..empty
        },
    ] {
        assert!(!retired_parent_is_closed(retired, true, held), "{held:?}");
        assert!(retired_parent_is_closed(SandboxStatus::Paused, false, held));
    }

    let paused = SandboxStatus::Paused;
    for (request, status, fence, settle, route) in [
        (Starts, paused, Some(7), true, RemovalRoute::Offline(7)),
        (Continues, paused, Some(7), true, RemovalRoute::Offline(7)),
        (Starts, paused, Some(7), false, RemovalRoute::Paused),
        (Starts, paused, None, true, RemovalRoute::Paused),
        (Continues, paused, Some(7), false, RemovalRoute::Waits),
        (Continues, paused, None, true, RemovalRoute::Waits),
        (Continues, retired, Some(7), true, RemovalRoute::Retired),
        (
            Starts,
            SandboxStatus::Active,
            Some(7),
            true,
            RemovalRoute::Runtime,
        ),
    ] {
        assert_eq!(removal_route(request, status, fence, settle), route);
    }

    let offline = RemovalRoute::Offline(7);
    assert!(parent_has_offline_gates(offline));
    for route in [
        RemovalRoute::Runtime,
        RemovalRoute::Retired,
        RemovalRoute::Waits,
        RemovalRoute::Paused,
    ] {
        assert!(!parent_has_offline_gates(route));
    }
    let (executing, fencing) = (OpExecPhase::Executing, OpExecPhase::FencingRollback);
    for (request, route, is_final, phase, waits) in [
        (Continues, RemovalRoute::Retired, true, None, true),
        (Continues, offline, true, None, true),
        (Continues, offline, false, Some(executing), false),
        (Continues, offline, false, Some(fencing), true),
        (Continues, offline, true, Some(fencing), false),
        (Continues, RemovalRoute::Retired, true, Some(fencing), false),
        (Starts, offline, false, None, false),
    ] {
        assert_eq!(
            admitted_removal_waits(request, route, is_final, phase),
            waits
        );
    }
}

#[test]
fn a_paused_sandbox_is_locked_only_without_other_work() {
    let mut parent = super::retained_decisions::sandbox();
    parent.revision = 9;
    parent.status = SandboxStatus::Retired;
    let action = "native_retirement_action_v1";
    let retired = offline_parent_filter(&parent, RemovalRoute::Retired, action)
        .ok()
        .unwrap();
    assert_eq!(
        retired,
        doc! {
            "_id": parent.id.as_str(), "owner": parent.owner.as_str(), "status": "retired",
            "revision": 9_i64, "ledger_maintenance": {"$exists": false},
        }
    );
    parent.status = SandboxStatus::Paused;
    let paused = offline_parent_filter(&parent, RemovalRoute::Offline(7), action)
        .ok()
        .unwrap();
    assert_eq!(paused.get_str("status").ok(), Some("paused"));
    for field in ["channel_reuse_cleanup_execution", action] {
        assert_eq!(
            paused.get(field),
            Some(&Bson::from(doc! {"$exists": false}))
        );
        assert!(!retired.contains_key(field));
    }
    parent.revision = u64::MAX;
    assert!(offline_parent_filter(&parent, RemovalRoute::Retired, action).is_err());
}

#[test]
fn a_removal_locks_the_observed_workspace_without_a_cleanup() {
    let mut workspace = super::workspace_removal_children::workspace();
    assert_eq!(
        workspace_removal_filter(&workspace).ok().unwrap(),
        doc! {
            "_id": "wks_fixture",
            "sandbox_id": "sbx_lifecycle",
            "owner": "owner",
            "document_schema_version": cma_core_store::DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "revision": 2_i64,
        }
    );
    workspace.revision = u64::MAX;
    assert!(workspace_removal_filter(&workspace).is_err());
}

#[test]
fn claimed_removal_reader_follows_caller_custody() {
    assert!(use_claimed_removal_reader(&Some("held Workspace")));
    assert!(!use_claimed_removal_reader(&Option::<&str>::None));
}
