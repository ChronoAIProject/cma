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
    assert_eq!(
        startup_ready_open_record(expected, expected, true, "digest", None),
        ReadyOpenCheck::ReadDigest
    );
    assert_eq!(
        startup_ready_open_record(expected, expected, true, "digest", Some("digest")),
        ReadyOpenCheck::Exact
    );
    assert_eq!(
        startup_ready_open_record(expected, expected, true, "digest", Some("other")),
        ReadyOpenCheck::Refuse
    );
    assert_eq!(
        startup_ready_open_record(expected, expected, false, "digest", Some("digest")),
        ReadyOpenCheck::Refuse
    );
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
        assert_eq!(
            startup_ready_open_record(expected, observed, true, "digest", None),
            ReadyOpenCheck::Refuse
        );
        assert_eq!(
            startup_ready_open_record(expected, observed, true, "digest", Some("digest")),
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
    assert!(startup_ready_log_pair(true, 8, 8));
    assert!(startup_ready_log_pair(true, 8, 9));
    assert!(!startup_ready_log_pair(true, 8, 7));
    assert!(!startup_ready_log_pair(false, 8, 9));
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
