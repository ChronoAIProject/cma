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

#[test]
fn only_terminal_open_failure_cleans_up_the_prepared_slot() {
    let classify = |reply: Result<Result<u8, u8>, (bool, u8)>| open_confirmation(reply);
    assert!(matches!(classify(Ok(Ok(3))), OpenConfirmation::Started(3)));
    assert!(matches!(classify(Ok(Err(5))), OpenConfirmation::Refused(5)));
    assert!(matches!(
        classify(Err((false, 7))),
        OpenConfirmation::CleanUp(7)
    ));
    assert!(matches!(
        classify(Err((true, 9))),
        OpenConfirmation::Retry(9)
    ));
}

#[test]
fn only_terminal_indeterminate_checkout_retains_evidence() {
    assert!(open_checkout_failure("worktree_add_indeterminate", false));
    assert!(!open_checkout_failure("worktree_add_indeterminate", true));
    assert!(!open_checkout_failure("worktree_add_failed", false));
}

#[test]
fn open_home_adoption_checks_exact_inode_and_overlap_first() {
    use OpenHomeAdoption::*;
    let stage = "original stage";
    assert!(matches!(
        open_home_adoption(true, Some(&stage), Some((7, false)), Some(Some(8))),
        VerifyStage(original) if std::ptr::eq(original, &stage)
    ));
    assert!(matches!(
        open_home_adoption::<&str>(true, None, Some((7, true)), None),
        Refuse
    ));
    assert!(matches!(
        open_home_adoption(true, Some(&stage), None, None),
        Refuse
    ));
    for (adoption, inode, expected) in [
        (Some((7, true)), None, Ready),
        (Some((7, false)), None, InspectFinal),
        (Some((7, false)), Some(Some(7)), MarkPopulated),
        (Some((7, false)), Some(Some(8)), Populate),
        (Some((7, false)), Some(None), Populate),
        (None, Some(Some(7)), Populate),
    ] {
        let actual = open_home_adoption(false, Some(&stage), adoption, inode);
        assert_eq!(
            std::mem::discriminant(&actual),
            std::mem::discriminant(&expected)
        );
    }
}
