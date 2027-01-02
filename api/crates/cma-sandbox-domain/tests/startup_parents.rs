use cma_sandbox_domain::lease::startup_parents::*;

#[test]
fn ready_comparison_reads_only_the_exact_present_pair() {
    let expected = [1, 2];
    let observed = [1, 3];
    let mut calls = Vec::new();
    assert!(ready_record_equal(
        Some(&expected),
        Some(&expected),
        |left, right| {
            calls.push((*left, *right));
            left == right
        }
    ));
    assert!(!ready_record_equal(
        Some(&expected),
        Some(&observed),
        |left, right| {
            calls.push((*left, *right));
            left == right
        }
    ));
    assert!(!ready_record_equal(Some(&expected), None, |_, _| panic!(
        "absent record compared"
    )));
    assert!(ready_record_equal::<&[i32; 2], _>(
        None,
        None,
        |_, _| panic!("two absent records compared")
    ));
    assert_eq!(calls, [(expected, expected), (expected, observed)]);
}

#[test]
fn ready_requires_both_parent_fences_and_the_exact_checkout() {
    use StartupParentScope::{Checkout, Identity};

    let claimed = StartupParents {
        sandbox: "sandbox",
        sandbox_created_at: "sandbox-created",
        runtime: Some(&7),
        home: Some(&9),
        generation_high_water: 3,
        workspace: "workspace",
        workspace_name: "checkout",
        workspace_created_at: "workspace-created",
        sandbox_fence: Some(11),
        workspace_fence: Some(12),
        commit: Some("commit"),
    };
    let matches = |current, scope| {
        startup_parents_match(current, claimed, scope, PartialEq::eq, PartialEq::eq)
    };
    assert!(matches(claimed, Checkout));
    let changed_commit = StartupParents {
        commit: Some("other"),
        ..claimed
    };
    assert!(matches(changed_commit, Identity));
    assert!(!matches(changed_commit, Checkout));
    for changed in [
        StartupParents {
            sandbox: "foreign",
            ..claimed
        },
        StartupParents {
            sandbox_created_at: "other-time",
            ..claimed
        },
        StartupParents {
            runtime: None,
            ..claimed
        },
        StartupParents {
            runtime: Some(&8),
            ..claimed
        },
        StartupParents {
            home: None,
            ..claimed
        },
        StartupParents {
            home: Some(&10),
            ..claimed
        },
        StartupParents {
            generation_high_water: 4,
            ..claimed
        },
        StartupParents {
            workspace: "foreign",
            ..claimed
        },
        StartupParents {
            workspace_name: "foreign",
            ..claimed
        },
        StartupParents {
            workspace_created_at: "other-time",
            ..claimed
        },
        StartupParents {
            sandbox_fence: Some(12),
            ..claimed
        },
        StartupParents {
            workspace_fence: Some(13),
            ..claimed
        },
    ] {
        assert!(!matches(changed, Identity));
        assert!(!matches(changed, Checkout));
    }
    let absent_runtime = StartupParents {
        runtime: None,
        ..claimed
    };
    assert!(!startup_parents_match(
        absent_runtime,
        absent_runtime,
        Checkout,
        PartialEq::eq,
        PartialEq::eq
    ));
    let no_home_or_commit = StartupParents {
        home: None,
        commit: None,
        ..claimed
    };
    assert!(startup_parents_match(
        no_home_or_commit,
        no_home_or_commit,
        Checkout,
        PartialEq::eq,
        PartialEq::eq
    ));
}
