use cma_runtime::start_agent_open::*;

#[test]
fn open_slot_binding_retains_cleanup_and_fence_precedence() {
    use OpenSlotBinding::*;
    let request = OpenSlotIdentity {
        operation: "op",
        workspace: "workspace",
        worktree_workspace: "workspace",
        worktree: "tree",
    };
    let retained = RetainedOpenSlot {
        identity: OpenSlotIdentity {
            operation: "old",
            worktree: "retained",
            ..request
        },
        cleanup: true,
        refused_fence: Some(7),
    };
    let exact = RetainedOpenSlot {
        identity: request,
        ..retained
    };
    assert_eq!(
        open_slot_binding(request, Some(retained), 8, None, true),
        ResumeCleanup
    );
    assert_eq!(
        open_slot_binding(request, Some(exact), 8, None, true),
        Reuse
    );
    assert_eq!(
        open_slot_binding(request, Some(retained), 8, None, false),
        Replace
    );
    assert_eq!(
        open_slot_binding(request, Some(retained), 7, None, false),
        Refuse
    );
    assert_eq!(
        open_slot_binding(request, None, 8, None, false),
        ReadCleanupEvidence
    );
    assert_eq!(
        open_slot_binding(request, None, 8, Some(None), false),
        Create
    );
    assert_eq!(
        open_slot_binding(request, None, 8, Some(Some(("op", "workspace"))), false),
        Refuse
    );
}

#[test]
fn open_checkout_preparation_keeps_refusal_and_fresh_home_priority() {
    use OpenCheckoutPreparation::*;
    let refusal = 3u64;
    let launch = 5u64;
    let other = 8u64;
    let classify = |failure, cleanup, registered, home, writer, fresh, launch| {
        open_checkout_preparation(failure, cleanup, registered, home, writer, fresh, launch)
    };
    let refused = classify(
        Some(&refusal),
        true,
        Some(&other),
        None,
        None,
        Some(&other),
        Some(&launch),
    );
    assert!(matches!(refused, CheckoutRefused(&3)));
    assert!(matches!(
        classify(
            None,
            true,
            Some(&other),
            None,
            None,
            Some(&other),
            Some(&launch)
        ),
        ResumeCleanup
    ));
    assert!(matches!(
        classify(
            None,
            false,
            Some(&other),
            None,
            None,
            Some(&other),
            Some(&launch)
        ),
        Publish
    ));
    assert!(matches!(
        classify(None, false, None, None, None, Some(&other), Some(&launch)),
        Early(&5)
    ));
    assert!(matches!(
        classify(
            None,
            false,
            None,
            None,
            Some(&other),
            Some(&other),
            Some(&launch)
        ),
        Stage
    ));
    assert!(matches!(
        classify(
            None,
            false,
            None,
            Some(&other),
            None,
            Some(&other),
            Some(&launch)
        ),
        Stage
    ));
    assert!(matches!(
        classify(None, false, None, None, None, Some(&other), None),
        Stage
    ));
}

#[test]
fn open_spawn_plan_keeps_prepared_home_material() {
    assert!(matches!(
        open_spawn_plan(None::<u64>),
        OpenSpawnPlan::ClaimWriter
    ));
    assert!(matches!(
        open_spawn_plan(Some("original home")),
        OpenSpawnPlan::FreshHome("original home")
    ));
}
