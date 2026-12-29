use cma_operation_runner::claim::{decode_removal_incumbent, Action};
use cma_operation_runner::memory_effect::{apply_memory_effect, WorkspaceEffect};
use cma_operation_runner::writer::{
    applied, authority, binding, cap_expiry, continuation, due, grant, live, next_revision,
    numbered_binding, numbered_expiry_first, observed_action, ordinary_write, page, paired_write,
    parent_allows_claim, plan_creation, plan_removal, publication_parent_matches,
    publication_target_matches, ClaimRequest, Commit, CreationSnapshot, Grant, LeasePlan,
    ObservedCustody, OrdinaryWrite, Page, ParentSnapshot, PublicationParent, PublicationTarget,
    RemovalSnapshot, WorkSchedule,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

#[test]
fn creation_keeps_original_identity_on_transfer_and_uses_exact_live_policy() {
    let request = |holder: &str, now_ms| ClaimRequest {
        holder: holder.to_owned(),
        now_ms,
    };
    let LeasePlan::Replace(original) = plan_creation(
        CreationSnapshot::First {
            operation_id: "workspace:wks_1:create".into(),
        },
        request("first", 1_000),
    ) else {
        panic!("first preparation must start");
    };
    assert_eq!(original.op_fence, 1);
    assert_eq!(original.lease_until_ms, 6_000);
    assert_eq!(original.deadline_at_ms, 181_000);
    assert_eq!(
        observed_action(
            &original,
            MajorOpKind::CreateWorkspace,
            ObservedCustody::Mongo {
                binding_matches: Some(false),
                origin_key_present: false
            },
            &request("second", 6_000),
        ),
        Action::Decline
    );
    let existing = |custody| CreationSnapshot::Existing {
        lease: &original,
        custody,
    };
    assert!(matches!(
        plan_creation(existing(ObservedCustody::Memory), request("first", 5_999)),
        LeasePlan::Resume
    ));
    assert!(matches!(
        plan_creation(
            existing(ObservedCustody::Mongo {
                binding_matches: Some(true),
                origin_key_present: false
            }),
            request("first", 5_999)
        ),
        LeasePlan::Decline
    ));
    let LeasePlan::Replace(taken) = plan_creation(
        existing(ObservedCustody::Mongo {
            binding_matches: Some(true),
            origin_key_present: false,
        }),
        request("second", 6_000),
    ) else {
        panic!("expired operation must transfer");
    };
    assert_eq!(taken.op_id, "workspace:wks_1:create");
    assert_eq!(taken.op_fence, 2);
    assert_eq!(taken.originating_fence(), 1);
    assert_eq!(taken.owner_member, "second");
    assert_eq!(taken.lease_until_ms, 11_000);
    assert_eq!(taken.deadline_at_ms, 181_000);
}

#[test]
fn removal_restart_changes_origin_only_when_no_target_was_pinned() {
    let original = ActiveOpLease::successor(
        None,
        "workspace:wks_1:remove:7".into(),
        MajorOpKind::RemoveWorkspace,
        "first".into(),
        0,
    )
    .unwrap();
    let snapshot = |target_present| RemovalSnapshot {
        workspace_status: WorkspaceStatus::Removing,
        lease: &original,
        custody: ObservedCustody::Mongo {
            binding_matches: Some(true),
            origin_key_present: false,
        },
        target_present,
        valid_removal: true,
        successor_id: "workspace:wks_1:remove-after:1".into(),
    };
    let request = || ClaimRequest {
        holder: "second".into(),
        now_ms: 180_000,
    };
    let LeasePlan::Restart(started) = plan_removal(snapshot(false), request()) else {
        panic!("expired removal without a pin must start again");
    };
    assert_eq!(started.op_id, "workspace:wks_1:remove-after:1");
    assert_eq!(started.op_fence, 2);
    assert_eq!(started.originating_fence(), 2);
    assert_eq!(started.deadline_at_ms, 360_000);
    let LeasePlan::Replace(taken) = plan_removal(snapshot(true), request()) else {
        panic!("the pinned effect must retain its identity");
    };
    assert_eq!(taken.op_id, "workspace:wks_1:remove:7");
    assert_eq!(taken.op_fence, 2);
    assert_eq!(taken.originating_fence(), 1);
    assert_eq!(taken.deadline_at_ms, 180_000);
    assert!(matches!(
        plan_removal(
            RemovalSnapshot {
                successor_id: original.op_id.clone(),
                ..snapshot(false)
            },
            request(),
        ),
        LeasePlan::Replace(_)
    ));
}

#[test]
fn publication_uses_current_write_authority_but_permits_renewal() {
    let original = ActiveOpLease::successor(
        None,
        "workspace:wks_1:create".into(),
        MajorOpKind::CreateWorkspace,
        "first".into(),
        1_000,
    )
    .unwrap();
    let renewed = original.renew(2_000).unwrap();
    assert!(authority(&renewed, &original, 1));
    assert!(!authority(&renewed, &original, 2));
    let taken = renewed.reacquire_expired(7_000).unwrap();
    assert!(!authority(&taken, &renewed, 1));
    assert!(authority(&taken, &taken, 1));
    let binding = numbered_binding(17, &taken);
    assert_eq!(
        (binding.work_fence, binding.write_fence, binding.origin),
        (17, 2, 1)
    );

    let parent = || PublicationParent {
        revision: 7,
        status: SandboxStatus::Active,
        key_generation: 1,
        lease: Some(&original),
    };
    assert!(publication_parent_matches(parent(), parent()));
    assert!(!publication_parent_matches(
        parent(),
        PublicationParent {
            lease: Some(&renewed),
            ..parent()
        }
    ));
    assert!(!publication_parent_matches(
        parent(),
        PublicationParent {
            key_generation: 2,
            ..parent()
        }
    ));
    let target = || PublicationTarget {
        runtime: "runtime",
        generation: 1,
        boot: "boot",
        home: "home",
    };
    assert!(publication_target_matches(Some(target()), target()));
    assert!(!publication_target_matches(None, target()));
    assert!(!publication_target_matches(
        Some(target()),
        PublicationTarget {
            generation: 2,
            ..target()
        }
    ));
    let live_against = |content_matches, status, work_until, holder, now| {
        live(content_matches, status, work_until, holder, &original, now)
    };
    let preparing = WorkspaceStatus::Preparing;
    assert!(live_against(true, preparing, Some(6_000), "first", 1_001));
    assert!(!live_against(false, preparing, Some(6_000), "first", 1_001));
    assert!(!live_against(true, preparing, None, "first", 1_001));
    assert!(!live_against(true, preparing, Some(1_001), "first", 1_001));
    assert!(!live_against(true, preparing, Some(6_001), "first", 6_000));
    assert!(!live_against(true, preparing, Some(6_000), "other", 1_001));
    assert!(!live_against(
        true,
        WorkspaceStatus::Removing,
        Some(6_000),
        "first",
        1_001
    ));
}

#[test]
fn write_results_preserve_errors_and_both_expiries() {
    let a = "2030-01-01T00:00:03Z";
    let b = "2030-01-01T00:00:04Z";
    assert!(numbered_expiry_first(b"24", b"23"));
    assert!(numbered_expiry_first(b"24", b"2"));
    assert!(!numbered_expiry_first(b"2", b"24"));
    assert!(!numbered_expiry_first(b"24", b"24"));
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::CreateWorkspace,
        "first".into(),
        0,
    )
    .unwrap();
    let pair = paired_write(&lease, 17, b.into(), a.into());
    assert_eq!(pair.numbered, &lease);
    assert_eq!(pair.ordinary_expiry, a);
    assert_eq!(
        (
            pair.binding.work_fence,
            pair.binding.write_fence,
            pair.binding.origin
        ),
        (17, 1, 1)
    );
    assert_eq!(cap_expiry(a.into(), b.into()), a);
    assert_eq!(cap_expiry(b.into(), a.into()), a);
    assert_eq!(cap_expiry(a.into(), a.into()), a);
    assert_eq!(next_revision(41), Some(42));
    assert_eq!(next_revision(u64::MAX), None);
    assert!(applied(2, Some(2)));
    assert!(!applied(2, Some(1)));
    assert!(!applied(2, None));
    assert_eq!(grant(Commit::<u8>::Committed), Grant::Granted);
    assert_eq!(grant(Commit::<u8>::Retry), Grant::Declined);
    assert_eq!(grant(Commit::Unknown(41)), Grant::Unavailable(41));
    assert_eq!(grant(Commit::Failed(42)), Grant::Unavailable(42));
}

#[test]
fn parent_page_and_binding_checks_refuse_before_a_write_or_decode() {
    let parent = ParentSnapshot {
        owner_matches: true,
        create_owns_workspace: false,
        archive_pending: false,
        capturing: false,
        deferred: true,
        bootstrap_ready: true,
        status: SandboxStatus::Provisioning,
    };
    assert!(parent_allows_claim(parent));
    assert!(!parent_allows_claim(ParentSnapshot {
        bootstrap_ready: false,
        ..parent
    }));
    assert!(!parent_allows_claim(ParentSnapshot {
        status: SandboxStatus::Rotating,
        ..parent
    }));
    assert!(!parent_allows_claim(ParentSnapshot {
        create_owns_workspace: true,
        ..parent
    }));
    assert_eq!(binding(false, Some(true)), None);
    assert_eq!(binding(true, None), Some(false));
    assert_eq!(binding(true, Some(false)), Some(false));
    assert_eq!(binding(true, Some(true)), Some(true));
    assert_eq!(page(0, 99, true, false, true), Page::Invalid);
    assert_eq!(page(99, 99, false, false, true), Page::Invalid);
    assert_eq!(page(99, 99, true, false, true), Page::Conflict);
    assert_eq!(page(99, 99, true, true, true), Page::Empty);
    assert_eq!(page(99, 99, true, true, false), Page::Read);
    assert!(!continuation(0, 0));
    assert!(!continuation(98, 99));
    assert!(continuation(99, 99));
    assert!(!continuation(100, 99));
}

#[test]
fn ordinary_claim_checks_due_work_before_the_fence_limit() {
    let schedule = || WorkSchedule {
        status: WorkspaceStatus::Preparing,
        ready_at: "2030-01-01T00:00:01Z",
        lease_until: Some("2030-01-01T00:00:03Z"),
    };
    assert!(!due(schedule(), "2030-01-01T00:00:02Z"));
    assert!(due(schedule(), "2030-01-01T00:00:03Z"));
    assert!(!due(
        WorkSchedule {
            status: WorkspaceStatus::Ready,
            ..schedule()
        },
        "2030-01-01T00:00:03Z"
    ));
    let now = "2030-01-01T00:00:03Z";
    let future = "2030-01-01T00:00:04Z";
    assert_eq!(
        ordinary_write(u64::MAX, true, now, future),
        OrdinaryWrite::InvalidLease
    );
    assert_eq!(
        ordinary_write(u64::MAX, false, now, now),
        OrdinaryWrite::InvalidLease
    );
    assert_eq!(
        ordinary_write(u64::MAX, false, now, future),
        OrdinaryWrite::Exhausted
    );
    assert_eq!(
        ordinary_write(17, false, now, future),
        OrdinaryWrite::Install {
            fence: 17,
            next_fence: 18
        }
    );
}

#[test]
fn memory_effect_keeps_all_retained_evidence_across_custody_changes() {
    let first = ActiveOpLease::successor(
        None,
        "workspace:demo:create".into(),
        MajorOpKind::CreateWorkspace,
        "worker-a".into(),
        0,
    )
    .unwrap();
    let mut effect = WorkspaceEffect::with_initial_lease(first);
    assert_eq!(effect.originating_fence, 1);
    assert_eq!(effect.target, None);
    assert_eq!(effect.discarded_initialization, None);
    assert!(effect.agents.is_empty());
    assert!(effect.worktrees.is_empty());
    assert_eq!(effect.directory_removal, None);
    effect.target = Some("runtime target");
    effect.discarded_initialization = Some(("workspace:demo:create".into(), 1));
    effect.agents = vec!["first agent", "second agent"];
    effect.worktrees = vec!["first tree", "second tree"];
    effect.directory_removal = Some("retained home");
    assert!(effect.initialization_discarded());

    let lease = effect.lease.take_over("worker-b".into(), 5_000).unwrap();
    let frame = apply_memory_effect(Some(effect), LeasePlan::Replace(lease))
        .unwrap()
        .unwrap();
    assert_eq!(frame.lease.op_fence, 2);
    assert_eq!(frame.originating_fence, 1);
    assert!(!frame.initialization_discarded());

    let lease = ActiveOpLease::successor(
        Some(&frame.lease),
        "workspace:demo:remove-after:2".into(),
        MajorOpKind::RemoveWorkspace,
        "worker-b".into(),
        10_000,
    )
    .unwrap();
    let restarted = apply_memory_effect(Some(frame.clone()), LeasePlan::Restart(lease))
        .unwrap()
        .unwrap();
    assert_eq!(restarted.lease.op_fence, 3);
    assert_eq!(restarted.originating_fence, 3);
    for kept in [frame, restarted] {
        assert_eq!(kept.target, Some("runtime target"));
        assert_eq!(
            kept.discarded_initialization,
            Some(("workspace:demo:create".into(), 1))
        );
        assert_eq!(kept.agents, ["first agent", "second agent"]);
        assert_eq!(kept.worktrees, ["first tree", "second tree"]);
        assert_eq!(kept.directory_removal, Some("retained home"));
    }
}

#[test]
fn removal_decode_checks_binding_before_running_the_decoder() {
    for (raw, binding_matches) in [(None, None), (Some("malformed"), Some(false))] {
        let refused = decode_removal_incumbent(raw, binding_matches, |_| -> Result<u8, &str> {
            panic!("refused rows must not reach the decoder");
        });
        assert_eq!(refused, Ok(None));
    }

    let corrupt = decode_removal_incumbent(Some("malformed"), None, |raw| -> Result<u8, &str> {
        assert_eq!(raw, "malformed");
        Err("malformed lease")
    });
    assert_eq!(corrupt, Err("malformed lease"));

    let decoded = decode_removal_incumbent(Some(41), Some(true), Ok::<u8, &str>);
    assert_eq!(decoded, Ok(Some(41)));
}
