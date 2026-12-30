use cma_kit_mongo::index_abort::{
    require_absent, require_acknowledged, require_predecessor, require_visible, PreviousAttempt,
};

#[test]
fn index_abort_requires_an_incomplete_manifest_and_exact_first_attempt() {
    let incomplete = Some(false);
    let running = PreviousAttempt {
        image: Some("release-image"),
        fence: Some(11),
        outcome: Some("running"),
    };
    let failed = PreviousAttempt {
        outcome: Some("failed"),
        ..running
    };
    assert_eq!(
        require_predecessor(incomplete, Some(running), "release-image", 11),
        Ok(())
    );
    assert_eq!(
        require_predecessor(incomplete, Some(failed), "release-image", 11),
        Ok(())
    );
    for completed in [None, Some(true)] {
        assert_eq!(
            require_predecessor(completed, None, "release-image", 11),
            Err("completed manifest requires reviewed forward recovery")
        );
    }
    assert_eq!(
        require_predecessor(incomplete, None, "release-image", 11),
        Err("abort requires an existing build attempt")
    );
    let mismatch = Err("abort attempt identity does not match");
    assert_eq!(
        require_predecessor(incomplete, Some(running), "other-image", 11),
        mismatch
    );
    assert_eq!(
        require_predecessor(incomplete, Some(running), "release-image", 12),
        mismatch
    );
    for attempt in [
        PreviousAttempt {
            outcome: Some("completed"),
            ..running
        },
        PreviousAttempt {
            outcome: None,
            ..running
        },
        PreviousAttempt {
            image: None,
            ..running
        },
        PreviousAttempt {
            fence: None,
            ..running
        },
    ] {
        assert_eq!(
            require_predecessor(incomplete, Some(attempt), "release-image", 11),
            mismatch
        );
    }
}

#[test]
fn index_abort_requires_target_visibility_then_acknowledged_absence() {
    assert_eq!(require_visible(Ok(0)), Ok(()));
    assert_eq!(
        require_visible(Ok(1)),
        Err("abort target is not visible; reconcile server build state")
    );
    assert_eq!(
        require_visible(Err("fixture inventory refusal")),
        Err("fixture inventory refusal")
    );
    assert_eq!(require_acknowledged(false), Ok(()));
    assert_eq!(
        require_acknowledged(true),
        Err("index drop acknowledgement uncertain; destructive barrier retained for reviewed forward recovery")
    );
    assert_eq!(require_absent(1), Ok(()));
    for count in [0, 2, usize::MAX] {
        assert_eq!(
            require_absent(count),
            Err("index remains after drop; destructive barrier retained for server reconciliation")
        );
    }
}
