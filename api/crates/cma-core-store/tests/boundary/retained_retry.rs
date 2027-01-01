use cma_core_store::agent_failure_pacing::retained_connection::rules::{
    captured_field, marker_cleared, parent_fence_range, park_readback, refusal_owner_matches,
    requeued_review_continues, retained_inspection_applies, retained_observation,
    retained_review_settled, retry_candidate_current, retry_held_until, retry_lineage_intact,
    retry_owner_accepted, retry_parents_ready, retry_step, same_observation,
    unknown_retry_committed, CapturedField, ParkReadback, RequeuedReview, RetainedObservation,
    RetainedReview, RetryCandidate, RetryLineage, RetryOwner, RetryRevisions, RetryStep,
    StoredPark, StoredRetry,
};
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use mongodb::bson::{doc, Bson, Document};

const OUTAGE: &str = "agent_runtime_unavailable";
const OBSERVED: RetryRevisions = RetryRevisions {
    agent: 1,
    command_generation: 2,
    sandbox: 3,
    workspace: 4,
    worktree: 5,
};
const STORED: StoredRetry<'static> = StoredRetry {
    class: OUTAGE,
    revisions: OBSERVED,
    attempts: 7,
    repeats: 2,
    until: Some(400),
};

#[test]
fn only_the_same_candidate_is_current() {
    assert!(retry_owner_accepted(None, "agent"));
    assert!(retry_owner_accepted(Some("agent"), "agent"));
    assert!(!retry_owner_accepted(Some("other"), "agent"));
    let candidate = RetryCandidate {
        agent: "agent",
        sandbox: "sandbox",
        conversation: "conversation",
        runtime_generation: 4,
        revision: 5,
        recovery_eligible: true,
        active_work: false,
        guidance_revision: 0,
        context_eligible: true,
    };
    assert!(retry_candidate_current(false, Some(candidate), &candidate));
    assert!(!retry_candidate_current(true, Some(candidate), &candidate));
    assert!(!retry_candidate_current(false, None, &candidate));
    let ineligible = RetryCandidate {
        recovery_eligible: false,
        ..candidate
    };
    assert!(!retry_candidate_current(
        false,
        Some(ineligible),
        &ineligible
    ));
    for changed in [
        RetryCandidate {
            agent: "other",
            ..candidate
        },
        RetryCandidate {
            sandbox: "other",
            ..candidate
        },
        RetryCandidate {
            conversation: "other",
            ..candidate
        },
        RetryCandidate {
            runtime_generation: 5,
            ..candidate
        },
        RetryCandidate {
            revision: 6,
            ..candidate
        },
        RetryCandidate {
            active_work: true,
            ..candidate
        },
        RetryCandidate {
            guidance_revision: 1,
            ..candidate
        },
        RetryCandidate {
            context_eligible: false,
            ..candidate
        },
    ] {
        assert!(
            !retry_candidate_current(false, Some(changed), &candidate),
            "{changed:?}"
        );
    }
}

#[test]
fn every_parent_names_the_same_chain() {
    let lineage = RetryLineage {
        agent: "agent",
        owner: "owner",
        sandbox: "sandbox",
        sandbox_owner: "owner",
        workspace: "workspace",
        workspace_owner: "owner",
        workspace_sandbox: "sandbox",
        worktree_owner: "owner",
        worktree_sandbox: "sandbox",
        worktree_workspace: "workspace",
        worktree_agent: Some("agent"),
    };
    assert!(retry_lineage_intact(&lineage));
    for changed in [
        RetryLineage {
            sandbox_owner: "other",
            ..lineage
        },
        RetryLineage {
            workspace_owner: "other",
            ..lineage
        },
        RetryLineage {
            workspace_sandbox: "other",
            ..lineage
        },
        RetryLineage {
            worktree_owner: "other",
            ..lineage
        },
        RetryLineage {
            worktree_sandbox: "other",
            ..lineage
        },
        RetryLineage {
            worktree_workspace: "other",
            ..lineage
        },
        RetryLineage {
            worktree_agent: Some("other"),
            ..lineage
        },
        RetryLineage {
            worktree_agent: None,
            ..lineage
        },
    ] {
        assert!(!retry_lineage_intact(&changed), "{changed:?}");
    }
    let ready = retry_parents_ready;
    let (active, workspace, worktree) = (
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        WorktreeStatus::Ready,
    );
    assert!(ready(active, workspace, worktree));
    assert!(!ready(SandboxStatus::Paused, workspace, worktree));
    assert!(!ready(active, WorkspaceStatus::Failed, worktree));
    assert!(!ready(active, workspace, WorktreeStatus::Removing));
}

#[test]
fn a_marker_holds_its_own_observation() {
    for (now, held) in [(99, false), (100, true), (399, true), (400, false)] {
        let until = held.then_some(400);
        assert_eq!(
            retry_held_until(Some(STORED), &OBSERVED, now),
            until,
            "{now}"
        );
    }
    assert_eq!(retry_held_until(None, &OBSERVED, 100), None);
    let unread = StoredRetry {
        until: None,
        ..STORED
    };
    assert_eq!(retry_held_until(Some(unread), &OBSERVED, 100), None);
    for changed in [
        RetryRevisions {
            agent: 9,
            ..OBSERVED
        },
        RetryRevisions {
            command_generation: 9,
            ..OBSERVED
        },
        RetryRevisions {
            sandbox: 9,
            ..OBSERVED
        },
        RetryRevisions {
            workspace: 9,
            ..OBSERVED
        },
        RetryRevisions {
            worktree: 9,
            ..OBSERVED
        },
    ] {
        assert!(!same_observation(&changed, &OBSERVED), "{changed:?}");
        assert_eq!(
            retry_held_until(Some(STORED), &changed, 100),
            None,
            "{changed:?}"
        );
    }
}

#[test]
fn only_the_same_refusal_counts_on() {
    let step = |attempts, repeats, base| RetryStep {
        attempts,
        repeats,
        base,
    };
    assert_eq!(
        retry_step(Some(STORED), OUTAGE, &OBSERVED, 20),
        step(8, 3, 20)
    );
    let full = StoredRetry {
        attempts: u32::MAX,
        repeats: 4,
        ..STORED
    };
    assert_eq!(
        retry_step(Some(full), OUTAGE, &OBSERVED, 0),
        step(u32::MAX, 4, 1)
    );
    assert_eq!(
        retry_step(Some(STORED), "agent_parent_not_ready", &OBSERVED, 301),
        step(1, 0, 300)
    );
    let moved = RetryRevisions {
        sandbox: 9,
        ..OBSERVED
    };
    assert_eq!(retry_step(Some(STORED), OUTAGE, &moved, 20), step(1, 0, 20));
    assert_eq!(retry_step(None, OUTAGE, &OBSERVED, 20), step(1, 0, 20));
}

#[test]
fn a_park_needs_its_connection_and_runtime() {
    assert!(retained_inspection_applies(true, false));
    assert!(!retained_inspection_applies(false, false));
    assert!(!retained_inspection_applies(true, true));
    use RetainedObservation::{Absent, Captured, Corrupt};
    for (connection, runtime, park, expected) in [
        (true, true, true, Captured),
        (true, true, false, Captured),
        (false, true, true, Corrupt),
        (true, false, true, Corrupt),
        (false, true, false, Absent),
        (true, false, false, Absent),
    ] {
        assert_eq!(retained_observation(connection, runtime, park), expected);
    }
}

#[test]
fn a_refused_confirmation_reads_the_stored_park() {
    let same = |left: &Document, right: &Document| left == right;
    let accepted = doc! {"id": "park", "generation": 1_i64, "binding": {"runtime_id": "runtime"}};
    let mut requeued = accepted.clone();
    requeued.insert("retry", true);
    let park = RequeuedReview {
        retry: true,
        review: &accepted,
        accepted: &accepted,
        requeued: &requeued,
        tried: &accepted,
    };
    assert!(requeued_review_continues(&park, same));
    let unasked = RequeuedReview {
        retry: false,
        ..park
    };
    assert!(!requeued_review_continues(&unasked, same));
    let repeated = RequeuedReview {
        tried: &requeued,
        ..park
    };
    assert!(!requeued_review_continues(&repeated, same));
    let restarted = doc! {"runtime_id": "runtime", "boot_id": "second"};
    for (field, value) in [
        ("generation", Bson::Int64(2)),
        ("generation", Bson::Int32(1)),
        ("binding", restarted.clone().into()),
    ] {
        let mut review = accepted.clone();
        review.insert(field, value);
        let changed = RequeuedReview {
            review: &review,
            ..park
        };
        assert!(!requeued_review_continues(&changed, same), "{field}");
    }

    let connection = doc! {"conversation_id": "conversation", "settled_fence": 3_i64};
    let other = doc! {"conversation_id": "conversation", "settled_fence": 4_i64};
    let binding = doc! {"runtime_id": "runtime"};
    let expected = RetainedReview {
        id: 1,
        connection: Some(&connection),
        binding: &binding,
        confirmed: false,
    };
    let done = RetainedReview {
        confirmed: true,
        ..expected
    };
    assert!(retained_review_settled(&done, &expected, same));
    assert!(!retained_review_settled(&expected, &expected, same));
    let replaced = RetainedReview {
        id: 2,
        connection: None,
        binding: &restarted,
        confirmed: false,
    };
    assert!(retained_review_settled(&replaced, &expected, same));
    // The same park, already confirmed, refuses another conversation, none, and another boot.
    for (connection, binding) in [
        (Some(&other), &binding),
        (None, &binding),
        (Some(&connection), &restarted),
    ] {
        let changed = RetainedReview {
            connection,
            binding,
            ..done
        };
        assert!(!retained_review_settled(&changed, &expected, same));
    }
}

#[test]
fn only_the_admitting_owner_parks_a_refusal() {
    let owner = RetryOwner {
        agent: "agent",
        instance: "worker",
        epoch: 7,
        protocol: 1,
    };
    assert!(refusal_owner_matches(&owner, &owner));
    for refused in [
        RetryOwner {
            agent: "other",
            ..owner
        },
        RetryOwner {
            instance: "other",
            ..owner
        },
        RetryOwner { epoch: 8, ..owner },
        RetryOwner {
            protocol: 2,
            ..owner
        },
    ] {
        assert!(!refusal_owner_matches(&owner, &refused), "{refused:?}");
    }
}

#[test]
fn captured_fields_keep_their_value_or_absence() {
    assert_eq!(captured_field(true), CapturedField::SameValue);
    assert_eq!(captured_field(false), CapturedField::StillAbsent);
    let range = parent_fence_range();
    assert_eq!(
        (range.stored_type, range.from, range.below),
        ("long", 0, i64::MAX)
    );
    assert!(unknown_retry_committed(true, true));
    assert!(!unknown_retry_committed(true, false) && !unknown_retry_committed(false, false));
}

#[test]
fn only_a_missing_park_settles_the_confirmation() {
    assert!(matches!(
        park_readback::<u8>(StoredPark::Missing),
        ParkReadback::Settled
    ));
    assert!(matches!(
        park_readback(StoredPark::Document(7)),
        ParkReadback::Compare(7)
    ));
    assert!(matches!(
        park_readback::<u8>(StoredPark::Other),
        ParkReadback::Corrupt
    ));
}

#[test]
fn any_captured_marker_is_cleared() {
    assert!(marker_cleared(Some(&Bson::Null)));
    assert!(marker_cleared(Some(&Bson::from(doc! {"attempts": 1}))));
    assert!(!marker_cleared::<Bson>(None));
}

#[test]
fn refusal_names_match_their_stored_form() {
    use cma_core_store::agent_failure_pacing::retained_connection::rules::{
        connection_refusal_name, ConnectionRetryRefusal,
    };

    for (refusal, name) in [
        (
            ConnectionRetryRefusal::RuntimeUnavailable,
            "agent_runtime_unavailable",
        ),
        (
            ConnectionRetryRefusal::ParentNotReady,
            "agent_parent_not_ready",
        ),
    ] {
        assert_eq!(connection_refusal_name(refusal), name);
        assert_eq!(
            mongodb::bson::serialize_to_bson(&refusal).unwrap(),
            Bson::String(name.into())
        );
    }
}
