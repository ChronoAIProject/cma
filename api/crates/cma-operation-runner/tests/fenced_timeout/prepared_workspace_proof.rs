use cma_operation_runner::fenced_timeout::prepared_workspace_proof::*;
use cma_runtime_wire::{
    wire::v4::{
        CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceReceipt, PublishedWorkspace,
        WorkspacePlan,
    },
    workspace::{WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource},
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

const COMMIT: &str = "0123456789abCDEF0123456789abCDEF01234567";
const BOOT: &str = "0123456789abcdef0123456789abcdef";

fn runtime() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some(BOOT.into()),
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(7),
        bound_at: "bound-now".into(),
    }
}

fn requests() -> (WorkspaceRequest, WorkspaceSetupRequest) {
    (
        WorkspaceRequest::with_clone_depth(
            "prepare",
            "workspace-id",
            "workspace",
            WorkspaceSource::Init,
            1,
        ),
        WorkspaceSetupRequest::with_timeouts(
            "setup",
            "workspace-id",
            "workspace",
            vec![],
            60,
            120,
            1024,
        ),
    )
}

#[test]
fn default_workspace_requires_exact_shape_and_version() {
    use PreparedWorkspaceInputs::*;
    assert!(matches!(
        prepared_workspace_inputs::<u64, u64>(&[], &[]),
        MissingWorkspace
    ));
    assert!(matches!(
        prepared_workspace_inputs(&[11, 12], &[21]),
        MissingWorkspace
    ));
    assert!(matches!(
        prepared_workspace_inputs(&[11], &[21, 22]),
        MissingPlan
    ));
    let workspace = [11u64];
    let plan = [21u64];
    let Original(retained_workspace, retained_plan) = prepared_workspace_inputs(&workspace, &plan)
    else {
        panic!("a single Workspace and plan must advance");
    };
    assert!(std::ptr::eq(retained_workspace, &workspace[0]));
    assert!(std::ptr::eq(retained_plan, &plan[0]));
    assert!(prepared_workspace_default(
        "workspace",
        Some("workspace"),
        0
    ));
    for (name, directory, commands) in [
        ("different", Some("workspace"), 0),
        ("workspace", None, 0),
        ("workspace", Some("different"), 0),
        ("workspace", Some("workspace"), 1),
    ] {
        assert!(!prepared_workspace_default(name, directory, commands));
    }
    for (version, initialized, matches) in [
        (1, false, true),
        (1, true, false),
        (2, false, false),
        (2, true, true),
        (3, true, false),
    ] {
        assert_eq!(prepared_workspace_version(version, initialized), matches);
    }
}

#[test]
fn stored_workspace_checks_complete_binding_and_receipts() {
    let runtime = runtime();
    assert!(prepared_workspace_binding_matches(
        "plan",
        "plan",
        &runtime,
        Some(&runtime)
    ));
    assert!(!prepared_workspace_binding_matches(
        "plan",
        "different",
        &runtime,
        Some(&runtime)
    ));
    assert!(!prepared_workspace_binding_matches(
        "plan", "plan", &runtime, None
    ));
    let mut changed = runtime.clone();
    changed.bound_at = "later".into();
    assert!(!prepared_workspace_binding_matches(
        "plan",
        "plan",
        &runtime,
        Some(&changed)
    ));

    let (prepare, setup) = requests();
    let recorded = PreparedWorkspaceReceipt {
        operation: "prepare",
        digest: &prepare.request_sha256,
        workspace: "workspace-id",
        name: "workspace",
        path: "/home/cma/workspace",
        commit: COMMIT,
        source_commit: Some("legacy-stored-source"),
    };
    let recorded_setup = PreparedWorkspaceSetupReceipt {
        operation: "setup",
        digest: &setup.request_sha256,
        workspace: "workspace-id",
        command_count: 0,
    };
    let stored = PreparedWorkspaceStored {
        released: false,
        native: Some((false, true)),
        commit: Some(COMMIT),
        setup_ready: true,
    };
    let matches = |stored, record, completion| {
        prepared_workspace_receipts_match(&runtime, stored, &prepare, &setup, record, completion)
    };
    assert!(matches(stored, recorded, Some(recorded_setup)));
    assert!(!matches(stored, recorded, None));
    assert!(matches(
        PreparedWorkspaceStored {
            setup_ready: false,
            ..stored
        },
        recorded,
        None
    ));
    for changed in [
        PreparedWorkspaceStored {
            native: None,
            ..stored
        },
        PreparedWorkspaceStored {
            native: Some((true, true)),
            ..stored
        },
        PreparedWorkspaceStored {
            native: Some((false, false)),
            ..stored
        },
        PreparedWorkspaceStored {
            released: true,
            ..stored
        },
        PreparedWorkspaceStored {
            commit: None,
            ..stored
        },
    ] {
        assert!(!matches(changed, recorded, Some(recorded_setup)));
    }
    for changed in [
        PreparedWorkspaceReceipt {
            operation: "other",
            ..recorded
        },
        PreparedWorkspaceReceipt {
            digest: "other",
            ..recorded
        },
        PreparedWorkspaceReceipt {
            workspace: "other",
            ..recorded
        },
        PreparedWorkspaceReceipt {
            name: "other",
            ..recorded
        },
        PreparedWorkspaceReceipt {
            path: "/home/cma/other",
            ..recorded
        },
    ] {
        assert!(!matches(stored, changed, Some(recorded_setup)));
    }
    let bad_commit = "z".repeat(40);
    assert!(!matches(
        PreparedWorkspaceStored {
            commit: Some(&bad_commit),
            ..stored
        },
        PreparedWorkspaceReceipt {
            commit: &bad_commit,
            ..recorded
        },
        Some(recorded_setup),
    ));
    assert!(!matches(
        stored,
        recorded,
        Some(PreparedWorkspaceSetupReceipt {
            command_count: 1,
            ..recorded_setup
        })
    ));
}

#[test]
fn initialization_binds_each_receiver_and_reply_coordinate() {
    let runtime = runtime();
    let (prepare, setup) = requests();
    let authority = PreparedWorkspaceInitialization {
        originating_fence: 1,
        request_fence: 3,
        response_fence: 3,
        sandbox: "sandbox",
        generation: 7,
        boot: BOOT,
        home: "home",
        workspace: None,
    };
    let payload = InitializeWorkspacePayload {
        rt_op_id: "initialize".into(),
        workspace: WorkspacePlan {
            workspace_id: "workspace-id".into(),
            name: "workspace".into(),
            source: WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
        setup: CommandPlan {
            commands: vec![],
            timeout_seconds: 60,
            total_timeout_seconds: 120,
            output_limit_bytes: 1024,
        },
    };
    let response = InitializeWorkspaceReceipt {
        rt_op_id: "initialize".into(),
        workspace: PublishedWorkspace {
            workspace_id: "workspace-id".into(),
            name: "workspace".into(),
            path: "/home/cma/workspace".into(),
            resolved_commit: COMMIT.into(),
            source_commit: None,
        },
        setup_commands: vec![],
    };
    let matches = |authority, payload, response| {
        prepared_workspace_initialization_matches(
            authority,
            "sandbox",
            "home",
            "initialize",
            &runtime,
            payload,
            response,
            &prepare,
            &setup,
        )
    };
    assert!(matches(authority, &payload, &response));
    for changed in [
        PreparedWorkspaceInitialization {
            originating_fence: 3,
            ..authority
        },
        PreparedWorkspaceInitialization {
            response_fence: 1,
            ..authority
        },
        PreparedWorkspaceInitialization {
            home: "other",
            ..authority
        },
        PreparedWorkspaceInitialization {
            boot: "other",
            ..authority
        },
        PreparedWorkspaceInitialization {
            generation: 5,
            ..authority
        },
        PreparedWorkspaceInitialization {
            workspace: Some("workspace-id"),
            ..authority
        },
    ] {
        assert!(!matches(changed, &payload, &response));
    }
    let mut changed = payload.clone();
    changed.setup.output_limit_bytes += 1;
    assert!(!matches(authority, &changed, &response));
    let mut changed = response.clone();
    changed.workspace.source_commit = Some(COMMIT.into());
    assert!(!matches(authority, &payload, &changed));

    let prepare_receipt = PreparedWorkspaceReceipt {
        operation: "prepare",
        digest: &prepare.request_sha256,
        workspace: "workspace-id",
        name: "workspace",
        path: "/home/cma/workspace",
        commit: COMMIT,
        source_commit: None,
    };
    let setup_receipt = PreparedWorkspaceSetupReceipt {
        operation: "setup",
        digest: &setup.request_sha256,
        workspace: "workspace-id",
        command_count: 0,
    };
    let reproduced = |prepare, setup| {
        prepared_workspace_reproduced_receipts(prepare, setup, prepare_receipt, setup_receipt)
    };
    assert!(reproduced(prepare_receipt, Some(setup_receipt)));
    assert!(!reproduced(prepare_receipt, None));
    assert!(!reproduced(
        PreparedWorkspaceReceipt {
            source_commit: Some(COMMIT),
            ..prepare_receipt
        },
        Some(setup_receipt)
    ));
    assert!(!reproduced(
        PreparedWorkspaceReceipt {
            commit: BOOT,
            ..prepare_receipt
        },
        Some(setup_receipt)
    ));
}

#[test]
fn workspace_snapshots_compare_complete_pairs_in_order() {
    use std::cell::RefCell;

    let sandbox = (11, 12);
    let workspace = (21, 22);
    let home = (31, 32);
    let expected = (&sandbox, &workspace, Some(&home));
    for (actual, accepted, comparisons) in [
        ((&(11, 13), &workspace, Some(&home)), false, &["sandbox"][..]),
        ((&sandbox, &(21, 23), Some(&home)), false, &["sandbox", "workspace"][..]),
        ((&sandbox, &workspace, None), false, &["sandbox", "workspace", "home"][..]),
        ((&sandbox, &workspace, Some(&(31, 33))), false, &["sandbox", "workspace", "home"][..]),
        (expected, true, &["sandbox", "workspace", "home"][..]),
    ] {
        let order = RefCell::new(Vec::new());
        let matches = prepared_workspace_snapshot_matches(
            actual,
            expected,
            |left, right| {
                order.borrow_mut().push("sandbox");
                assert!(std::ptr::eq(left, actual.0) && std::ptr::eq(right, expected.0));
                left == right
            },
            |left, right| {
                order.borrow_mut().push("workspace");
                assert!(std::ptr::eq(left, actual.1) && std::ptr::eq(right, expected.1));
                left == right
            },
            |left, right| {
                order.borrow_mut().push("home");
                assert_eq!(left.map(std::ptr::from_ref), actual.2.map(std::ptr::from_ref));
                assert_eq!(right.map(std::ptr::from_ref), expected.2.map(std::ptr::from_ref));
                left == right
            },
        );
        assert_eq!(matches, accepted);
        assert_eq!(order.into_inner(), comparisons);
    }
}

#[test]
fn workspace_validation_reads_only_the_required_evidence() {
    use std::cell::RefCell;
    use PreparedWorkspaceValidation::*;

    let initialization = String::from("original transcript");
    for (binding, home, receipts, order) in [
        (false, true, true, &[][..]),
        (true, false, true, &["home"][..]),
        (true, true, false, &["home", "receipts"][..]),
        (true, true, true, &["home", "receipts"][..]),
    ] {
        for original in [None, Some(&initialization)] {
            let reads = RefCell::new(Vec::new());
            let result = prepared_workspace_validation(
                binding,
                || {
                    reads.borrow_mut().push("home");
                    home
                },
                || {
                    reads.borrow_mut().push("receipts");
                    receipts
                },
                original,
            );
            match (binding, home, receipts, original, result) {
                (false, _, _, _, Mismatch)
                | (true, false, _, _, Mismatch)
                | (true, true, false, _, Mismatch)
                | (true, true, true, None, Valid) => {}
                (true, true, true, Some(expected), ReadInitialization(actual)) => {
                    assert!(std::ptr::eq(actual, expected));
                }
                _ => panic!("validation returned the wrong disposition"),
            }
            assert_eq!(reads.into_inner(), order);
        }
    }
}
