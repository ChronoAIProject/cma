use cma_operation_runner::claim::{decode_removal_incumbent, Action};
use cma_operation_runner::discovery::{append_discovery_row, discovery_cursor};
use cma_operation_runner::memory_effect::{
    apply_memory_effect, initial_memory_effect, initialization_discarded, plan_memory_creation,
    MemoryPreparation,
};
use cma_operation_runner::memory_write::{
    compared_custody, compared_expiry, ordinary_renews, plan_memory_write, publication_records,
    ComparedExpiry, MemoryWriteError, MemoryWriteRequest, OrdinaryCustody, PublicationLookupError,
};
use cma_operation_runner::transaction::{
    finish_claim, floor_retained, orphan_after_abort, parent_locked, parent_permit, scope_permit,
    stage_numbered, stage_work, ClaimPlacement,
};
use cma_operation_runner::writer::{
    applied, authority, binding, cap_expiry, continuation, due, grant, live, memory_claim_kind,
    next_revision, numbered_binding, numbered_expiry_first, observed_action, ordinary_write, page,
    paired_write, parent_allows_claim, plan_creation, plan_removal, publication_parent_matches,
    publication_target_matches, ClaimRequest, Commit, CreationSnapshot, Grant, LeasePlan,
    ObservedCustody, OrdinaryWrite, Page, ParentSnapshot, PublicationParent, PublicationTarget,
    RemovalSnapshot, WorkSchedule,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::placement::WorkScope;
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
        parent_owner: "owner",
        workspace_owner: "owner",
        create_owns_workspace: false,
        archive_pending: false,
        capturing: false,
        deferred: true,
        bootstrap_ready: true,
        status: SandboxStatus::Provisioning,
    };
    assert!(parent_allows_claim(parent));
    assert!(!parent_allows_claim(ParentSnapshot {
        workspace_owner: "different-owner",
        ..parent
    }));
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
    let empty = WorkScope {
        member_instance_id: "m",
        placement_revision: 7,
        protocol: 2,
        buckets: &[],
    };
    let assigned = WorkScope {
        buckets: &[1],
        ..empty
    };
    assert_eq!(page(0, 99, &empty, None, 1), Page::Invalid);
    assert_eq!(page(99, 99, &empty, Some(6), 1), Page::Invalid);
    assert_eq!(page(99, 99, &empty, Some(7), 1), Page::Conflict);
    assert_eq!(page(99, 99, &empty, None, 2), Page::Empty);
    assert_eq!(page(99, 99, &assigned, Some(7), 2), Page::Read);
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
        ordinary_write(u64::MAX, " \u{2003}", now, future),
        OrdinaryWrite::InvalidLease
    );
    assert_eq!(
        ordinary_write(u64::MAX, "holder", now, now),
        OrdinaryWrite::InvalidLease
    );
    assert_eq!(
        ordinary_write(u64::MAX, "holder", now, future),
        OrdinaryWrite::Exhausted
    );
    assert_eq!(
        ordinary_write(17, " holder ", now, future),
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
    let mut effect = initial_memory_effect(first);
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
    assert!(initialization_discarded(&effect));

    let lease = effect.lease.take_over("worker-b".into(), 5_000).unwrap();
    let frame = apply_memory_effect(Some(effect), LeasePlan::Replace(lease))
        .unwrap()
        .unwrap();
    assert_eq!(frame.lease.op_fence, 2);
    assert_eq!(frame.originating_fence, 1);
    assert!(!initialization_discarded(&frame));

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

#[test]
fn discovery_rejects_an_outside_row_and_uses_the_last_key() {
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: 7,
        buckets: &[4, 8],
        placement_revision: 3,
    };
    let mut rows = Vec::new();
    let first = ("2030-01-01T00:00:00Z", "workspace-a");
    let last = ("2030-01-01T00:00:01Z", "workspace-b");
    assert!(append_discovery_row(&mut rows, first, &scope, 3, 4, 4).is_ok());
    assert!(append_discovery_row(&mut rows, last, &scope, 4, 8, 8).is_err());
    assert!(append_discovery_row(&mut rows, last, &scope, 3, 8, 4).is_err());
    assert!(append_discovery_row(&mut rows, last, &scope, 3, 9, 9).is_err());
    assert_eq!(rows, [first]);
    assert!(discovery_cursor(&rows, 2, 3).is_none());
    assert!(append_discovery_row(&mut rows, last, &scope, 3, 8, 8).is_ok());
    let cursor = discovery_cursor(&rows, 2, 3).unwrap();
    assert_eq!(cursor.placement_revision, 3);
    assert_eq!(*cursor.after, ("2030-01-01T00:00:01Z", "workspace-b"));
    assert!(discovery_cursor(&rows, 1, 3).is_none());
}

#[test]
fn scoped_transaction_requires_each_write_and_a_confirmed_commit() {
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: 7,
        buckets: &[4],
        placement_revision: 3,
    };
    let placement = || ClaimPlacement {
        revision: 3,
        shard: 4,
        canonical_shard: 4,
        candidate_parent: "sandbox",
        workspace_parent: "sandbox",
    };
    let schedule = || WorkSchedule {
        status: WorkspaceStatus::Preparing,
        ready_at: "2030-01-01T00:00:00Z",
        lease_until: None,
    };
    let permit =
        || scope_permit(&scope, 7, placement(), schedule(), "2030-01-01T00:00:00Z").unwrap();
    let parent_snapshot = ParentSnapshot {
        parent_owner: "owner",
        workspace_owner: "owner",
        create_owns_workspace: false,
        archive_pending: false,
        capturing: false,
        deferred: false,
        bootstrap_ready: false,
        status: SandboxStatus::Active,
    };
    let parent = || parent_permit(permit(), parent_snapshot, 33).unwrap();
    assert_eq!(parent().revision(), 33);
    assert!(scope_permit(&scope, 8, placement(), schedule(), "2030-01-01T00:00:00Z").is_none());
    assert!(scope_permit(
        &scope,
        7,
        ClaimPlacement {
            workspace_parent: "different",
            ..placement()
        },
        schedule(),
        "2030-01-01T00:00:00Z"
    )
    .is_none());
    assert!(parent_permit(
        permit(),
        ParentSnapshot {
            capturing: true,
            ..parent_snapshot
        },
        33
    )
    .is_none());
    assert!(parent_locked(parent(), 2).is_none());
    let lock = || parent_locked(parent(), 1).unwrap();
    assert_eq!(
        floor_retained(lock(), Err("floor write failed")).err(),
        Some("floor write failed")
    );
    let floor = || floor_retained(lock(), Ok::<(), &str>(())).unwrap();
    assert!(stage_work::<u8>(floor(), None).is_none());
    assert!(stage_numbered(stage_work(floor(), Some(41u8)).unwrap(), false).is_none());
    let staged = || stage_numbered(stage_work(floor(), Some(41u8)).unwrap(), true).unwrap();
    assert_eq!(
        finish_claim(staged(), Commit::<&str>::Committed),
        Ok(Some(41))
    );
    assert_eq!(finish_claim(staged(), Commit::<&str>::Retry), Ok(None));
    assert_eq!(
        finish_claim(staged(), Commit::Unknown("unknown")),
        Err("unknown")
    );
    assert_eq!(
        finish_claim(staged(), Commit::Failed("driver")),
        Err("driver")
    );
    assert_eq!(
        orphan_after_abort("retained witness", Err("abort reply lost"), false),
        Some("retained witness")
    );
    assert_eq!(
        orphan_after_abort("retained witness", Ok::<(), &str>(()), true),
        None
    );
}

#[test]
fn memory_claim_refuses_before_advancing_a_revision() {
    let parent = ParentSnapshot {
        parent_owner: "owner",
        workspace_owner: "owner",
        create_owns_workspace: false,
        archive_pending: false,
        capturing: false,
        deferred: false,
        bootstrap_ready: false,
        status: SandboxStatus::Active,
    };
    let schedule = || WorkSchedule {
        status: WorkspaceStatus::Preparing,
        ready_at: "2030-01-01T00:00:00Z",
        lease_until: None,
    };
    let now = "2030-01-01T00:00:00Z";
    assert_eq!(
        memory_claim_kind(true, parent, schedule(), now),
        Some(MajorOpKind::CreateWorkspace)
    );
    assert_eq!(memory_claim_kind(false, parent, schedule(), now), None);
    assert_eq!(
        memory_claim_kind(
            true,
            ParentSnapshot {
                workspace_owner: "different-owner",
                ..parent
            },
            schedule(),
            now
        ),
        None
    );
    assert_eq!(
        memory_claim_kind(
            true,
            parent,
            WorkSchedule {
                status: WorkspaceStatus::Removing,
                ..schedule()
            },
            now
        ),
        Some(MajorOpKind::RemoveWorkspace)
    );
}

#[test]
fn memory_writes_keep_the_effect_and_give_work_errors_priority() {
    let lease = ActiveOpLease::successor(
        None,
        "workspace:wks_1:create".into(),
        MajorOpKind::CreateWorkspace,
        "holder".into(),
        0,
    )
    .unwrap();
    let mut effect = initial_memory_effect::<u8, u8, u8, u8>(lease);
    effect.target = Some(13);
    let request = || MemoryWriteRequest {
        previous_revision: 7,
        work_fence: 11,
        holder: "holder".into(),
        now: "2030-01-01T00:00:00Z",
        requested_expiry: "2030-01-01T00:00:06Z".into(),
        numbered_expiry: "2030-01-01T00:00:05Z".into(),
    };
    let plan = plan_memory_write(effect.clone(), request()).unwrap();
    assert_eq!(plan.revision, 8);
    assert_eq!(plan.fence, 11);
    assert_eq!(plan.next_fence, 12);
    assert_eq!(plan.holder, "holder");
    assert_eq!(plan.expiry, "2030-01-01T00:00:05Z");
    assert_eq!(plan.effect.target, Some(13));
    assert_eq!(plan.effect.originating_fence, 1);
    assert_eq!(plan.effect.lease.op_fence, 1);
    assert_eq!(
        plan_memory_write(
            effect.clone(),
            MemoryWriteRequest {
                holder: " \u{2003}".into(),
                previous_revision: u64::MAX,
                work_fence: u64::MAX,
                ..request()
            }
        )
        .err(),
        Some(MemoryWriteError::InvalidLease)
    );
    assert_eq!(
        plan_memory_write(
            effect.clone(),
            MemoryWriteRequest {
                previous_revision: u64::MAX,
                work_fence: u64::MAX,
                ..request()
            }
        )
        .err(),
        Some(MemoryWriteError::FenceExhausted)
    );
    assert_eq!(
        plan_memory_write(
            effect,
            MemoryWriteRequest {
                previous_revision: u64::MAX,
                ..request()
            }
        )
        .err(),
        Some(MemoryWriteError::RevisionExhausted)
    );
}

#[test]
fn publication_rejects_shortened_expiry_and_keeps_lookup_error_order() {
    let lease = |expiry| OrdinaryCustody {
        holder: "holder",
        fence: 7,
        expiry,
    };
    let earlier = "2030-01-01T00:00:04Z";
    let later = "2030-01-01T00:00:05Z";
    assert!(ordinary_renews(lease(earlier), lease(later)));
    assert!(!ordinary_renews(lease(later), lease(earlier)));
    assert!(!ordinary_renews(
        lease(earlier),
        OrdinaryCustody {
            fence: 8,
            ..lease(later)
        }
    ));
    assert_eq!(
        publication_records(None::<u8>, None::<u32>),
        Err(PublicationLookupError::MissingEffect)
    );
    assert_eq!(
        publication_records(Some(41u8), None::<u32>),
        Err(PublicationLookupError::MissingWorkspace)
    );
    assert_eq!(publication_records(Some(41u8), Some(17u32)), Ok((41, 17)));
}

#[test]
fn a_released_workspace_is_compared_without_numbered_custody() {
    assert_eq!(compared_custody(Some("stored"), Some(4)), Some(4));
    assert_eq!(compared_custody(Some("stored"), None::<u8>), None);
    assert_eq!(compared_custody(None::<&str>, Some(4)), None);
    assert_eq!(compared_custody(None::<&str>, None::<u8>), None);
}

#[test]
fn a_stored_expiry_counts_only_for_a_readable_renewal() {
    let lease = |holder, fence, expiry| {
        Some(OrdinaryCustody {
            holder,
            fence,
            expiry,
        })
    };
    let readable = |stamp: &str| stamp.starts_with("2030");
    for (stored, expected, compared) in [
        (None, None, ComparedExpiry::Expected),
        (lease("a", 7, "2030-05"), None, ComparedExpiry::Expected),
        (None, lease("a", 7, "2030-05"), ComparedExpiry::Expected),
        (
            lease("a", 7, "2030-05"),
            lease("a", 7, "2030-04"),
            ComparedExpiry::Stored,
        ),
        (
            lease("a", 7, "2030-04"),
            lease("a", 7, "2030-04"),
            ComparedExpiry::Stored,
        ),
        (
            lease("a", 7, "2030-04"),
            lease("a", 7, "2030-05"),
            ComparedExpiry::Expected,
        ),
        (
            lease("b", 7, "2030-05"),
            lease("a", 7, "2030-04"),
            ComparedExpiry::Expected,
        ),
        (
            lease("a", 8, "2030-05"),
            lease("a", 7, "2030-04"),
            ComparedExpiry::Expected,
        ),
        (lease("a", 7, "later"), None, ComparedExpiry::Unreadable),
        (None, lease("a", 7, "later"), ComparedExpiry::Unreadable),
        (
            lease("a", 7, "2030-05"),
            lease("a", 7, "2029"),
            ComparedExpiry::Unreadable,
        ),
    ] {
        assert_eq!(compared_expiry(stored, expected, readable), compared);
    }
}

#[test]
fn memory_creation_requires_unclaimed_preparation() {
    let first = || MemoryPreparation {
        preparing: true,
        resolved_commit_present: false,
        prepare_recovery_present: false,
        attempts: 0,
        work_lease_present: false,
        next_work_fence: 1,
    };
    let plan = |preparation, incumbent| {
        plan_memory_creation(
            preparation,
            incumbent,
            "workspace:wks_1:create".into(),
            ClaimRequest {
                holder: "holder".into(),
                now_ms: 1_000,
            },
        )
    };
    for preparation in [
        MemoryPreparation {
            work_lease_present: true,
            ..first()
        },
        MemoryPreparation {
            next_work_fence: 2,
            ..first()
        },
        MemoryPreparation {
            attempts: 1,
            ..first()
        },
    ] {
        assert!(matches!(plan(preparation, None), LeasePlan::Decline));
    }
    let LeasePlan::Replace(lease) = plan(first(), None) else {
        panic!("the first claim must create its lease");
    };
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.originating_fence(), 1);
    assert!(matches!(plan(first(), Some(&lease)), LeasePlan::Resume));
}
