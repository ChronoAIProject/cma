use cma_core_store::operation_rules::startup_ready_record_rules::*;

#[test]
fn ready_reads_the_digest_only_for_the_pinned_open() {
    let expected = ReadyOpenIdentity {
        key: "open-key",
        agent: "agent",
        workspace: "workspace",
        worktree: "worktree",
        base: "base-commit",
    };
    let check = |observed, provenance, digest| {
        startup_ready_open_record(
            expected,
            observed,
            (&7u8, provenance),
            PartialEq::eq,
            "digest",
            digest,
        )
    };
    assert_eq!(check(expected, Some(&7), None), ReadyOpenCheck::ReadDigest);
    assert_eq!(
        check(expected, Some(&7), Some("digest")),
        ReadyOpenCheck::Exact
    );
    assert_eq!(
        check(expected, Some(&7), Some("other")),
        ReadyOpenCheck::Refuse
    );
    assert_eq!(
        check(expected, Some(&8), Some("digest")),
        ReadyOpenCheck::Refuse
    );
    assert_eq!(check(expected, None, None), ReadyOpenCheck::Refuse);
    for observed in [
        ReadyOpenIdentity {
            key: "other",
            ..expected
        },
        ReadyOpenIdentity {
            agent: "other",
            ..expected
        },
        ReadyOpenIdentity {
            workspace: "other",
            ..expected
        },
        ReadyOpenIdentity {
            worktree: "other",
            ..expected
        },
        ReadyOpenIdentity {
            base: "other",
            ..expected
        },
    ] {
        assert_eq!(check(observed, Some(&7), None), ReadyOpenCheck::Refuse);
        assert_eq!(
            check(observed, Some(&7), Some("digest")),
            ReadyOpenCheck::Refuse
        );
    }
}

#[test]
fn ready_timestamp_keeps_the_proposed_text_on_a_tie() {
    use ReadyTimestamp::{Current, Proposed};
    for (current, proposed, expected) in [
        (None, None, Proposed),
        (None, Some(0), Proposed),
        (Some(0), None, Current),
        (Some(7), Some(6), Current),
        (Some(7), Some(7), Proposed),
        (Some(7), Some(8), Proposed),
    ] {
        assert_eq!(startup_ready_timestamp_source(current, proposed), expected);
    }
}

#[test]
fn ready_log_pair_requires_exact_entries_and_an_inclusive_head() {
    assert!(startup_ready_log_pair(
        (&[1, 2], &[1, 2]),
        PartialEq::eq,
        8,
        8
    ));
    assert!(startup_ready_log_pair(
        (&[1, 2], &[1, 2]),
        PartialEq::eq,
        8,
        9
    ));
    assert!(!startup_ready_log_pair(
        (&[1, 2], &[1, 2]),
        PartialEq::eq,
        8,
        7
    ));
    assert!(!startup_ready_log_pair(
        (&[1, 2], &[1, 3]),
        PartialEq::eq,
        8,
        9
    ));
}

#[test]
fn ready_requires_one_pinned_row_before_selecting_the_log_writer() {
    use ReadyRowWrite::*;
    for segmented in [None, Some(true), Some(false)] {
        assert_eq!(startup_ready_row_write(0, segmented), Superseded);
        assert_eq!(startup_ready_row_write(2, segmented), Superseded);
    }
    assert_eq!(startup_ready_row_write(1, None), ReadLogFormat);
    assert_eq!(startup_ready_row_write(1, Some(true)), Segmented);
    assert_eq!(startup_ready_row_write(1, Some(false)), Legacy);
}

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

#[test]
fn retained_ready_decode_distinguishes_a_record_from_absence_and_malformed_data() {
    use cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_decoded_record;
    use mongodb::bson::{Bson, doc};

    let row = doc! { "open": Bson::String("recorded Open".into()), "broken": Bson::Null };
    let decode = |field| {
        startup_ready_decoded_record(
            row.get(field)
                .cloned()
                .map(mongodb::bson::deserialize_from_bson::<String>),
        )
    };
    assert_eq!(decode("open").as_deref(), Some("recorded Open"));
    assert_eq!(decode("broken"), None);
    assert_eq!(decode("missing"), None);
}

#[test]
fn ready_bson_log_head_preserves_presence_width_and_sign() {
    use cma_core_store::operation_rules::startup_readback_rules::ReadyLogHead;
    use cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_bson_log_head;
    use mongodb::bson::{Bson, doc};

    let row = doc! { "negative": Bson::Int64(-7), "int32": Bson::Int32(3), "null": Bson::Null };
    let head = |field| startup_ready_bson_log_head(row.get(field).map(Bson::as_i64));
    assert!(matches!(head("missing"), ReadyLogHead::Missing));
    assert!(matches!(head("int32"), ReadyLogHead::Invalid));
    assert!(matches!(head("null"), ReadyLogHead::Invalid));
    assert!(matches!(head("negative"), ReadyLogHead::Recorded(-7)));
}
