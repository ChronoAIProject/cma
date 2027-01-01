use cma_sandbox_ops::worker::receiver_placement_rules::placement_loss_reason;

#[test]
fn placement_loss_reason_rule() {
    assert_eq!(
        placement_loss_reason(None),
        "placement expired or withdrawn"
    );
    assert_eq!(
        placement_loss_reason(Some(false)),
        "shard left the lease member"
    );
    assert_eq!(
        placement_loss_reason(Some(true)),
        "placement deadline passed or its watch closed"
    );
}

#[tokio::test(start_paused = true)]
async fn receiver_renewal_checks_both_expiry_edges() {
    use cma_sandbox_ops::worker::receiver_placement::{
        ensure_renewal_placement, RENEWAL_GRANT_MIN_REMAINING,
    };
    use std::{cell::Cell, time::Duration};
    use tokio::time::{advance, Instant};

    let started = Instant::now();
    let expired = ensure_renewal_placement(started, || panic!("expired read"), async {
        panic!("expired refresh")
    })
    .await;
    assert_eq!(expired, None);

    let original = started + Duration::from_secs(3);
    let exact_margin = started + RENEWAL_GRANT_MIN_REMAINING;
    let kept = ensure_renewal_placement(original, || Some(exact_margin), async {
        panic!("exact margin triggered refresh")
    })
    .await;
    assert_eq!(kept, Some(exact_margin));

    let absent =
        ensure_renewal_placement(original, || None, async { panic!("absent refreshed") }).await;
    assert_eq!(absent, None);

    for (during_refresh, remains_live) in [
        (Duration::from_secs(2), true),
        (Duration::from_secs(3), false),
    ] {
        let started = Instant::now();
        let previous = started + Duration::from_secs(3);
        let fresh = previous + RENEWAL_GRANT_MIN_REMAINING;
        let reads = Cell::new(0);
        let refreshed = Cell::new(false);
        let result = ensure_renewal_placement(
            previous,
            || {
                reads.set(reads.get() + 1);
                Some(if refreshed.get() { fresh } else { started })
            },
            async {
                assert_eq!(reads.get(), 1);
                advance(during_refresh).await;
                refreshed.set(true);
                false
            },
        )
        .await;
        assert_eq!(Instant::now(), started + during_refresh);
        assert_eq!(reads.get(), 2);
        assert!(refreshed.get());
        assert_eq!(result, remains_live.then_some(fresh));
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_grant_refresh_keeps_store_and_placement_order() {
    use cma_sandbox_ops::worker::receiver_placement::{
        refresh_renewal_grant, RENEWAL_GRANT_MIN_REMAINING,
    };
    use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{advance, Instant};

    let now = Instant::now();
    let calls = RefCell::new(Vec::new());
    let live_until = now + RENEWAL_GRANT_MIN_REMAINING;

    refresh_renewal_grant(
        MajorOpKind::ReviveSandbox,
        |status| {
            let calls = &calls;
            async move {
                assert_eq!(status, SandboxStatus::Reviving);
                calls.borrow_mut().push("store");
                advance(Duration::from_millis(1)).await;
                Err::<(), _>("unavailable")
            }
        },
        || {
            assert_eq!(Instant::now(), now + Duration::from_millis(1));
            calls.borrow_mut().push("placement");
            Some(live_until)
        },
        async {
            calls.borrow_mut().push("refresh");
            false
        },
    )
    .await;
    assert_eq!(*calls.borrow(), ["store", "placement", "refresh"]);

    calls.borrow_mut().clear();
    refresh_renewal_grant(
        MajorOpKind::StartAgent,
        |_| async {
            panic!("a child operation has no Sandbox phase");
        },
        || {
            calls.borrow_mut().push("placement");
            Some(Instant::now() + RENEWAL_GRANT_MIN_REMAINING)
        },
        async { panic!("placement at the exact margin needs no refresh") },
    )
    .await;
    assert_eq!(*calls.borrow(), ["placement"]);

    calls.borrow_mut().clear();
    refresh_renewal_grant(
        MajorOpKind::PauseSandbox,
        |status| {
            let calls = &calls;
            async move {
                assert_eq!(status, SandboxStatus::Pausing);
                calls.borrow_mut().push("store");
            }
        },
        || {
            calls.borrow_mut().push("placement");
            None
        },
        async { panic!("an absent placement needs no refresh") },
    )
    .await;
    assert_eq!(*calls.borrow(), ["store", "placement"]);
}

#[tokio::test(start_paused = true)]
async fn exact_expiry_refuses_before_the_effect_is_polled() {
    use cma_sandbox_ops::worker::receiver_placement::while_placed;
    use std::cell::Cell;
    use std::time::Duration;
    use tokio::time::{sleep_until, Instant};

    let started = Instant::now();
    let polled = Cell::new(false);
    let result = while_placed(|| Some(started), async {
        polled.set(true);
        7u8
    })
    .await;
    assert_eq!(result, None);
    assert!(!polled.get());
    let expiry = started + Duration::from_secs(1);
    let result = while_placed(|| Some(expiry), async {
        sleep_until(expiry).await;
        7u8
    })
    .await;
    assert_eq!(result, None);
    assert_eq!(Instant::now(), expiry);
}

#[tokio::test(start_paused = true)]
async fn revision_resamples_placement_and_stops_the_parked_effect() {
    use cma_sandbox_ops::worker::receiver_placement::while_held;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::watch;
    use tokio::time::{sleep_until, Instant};

    let started = Instant::now();
    let (sender, mut revisions) = watch::channel(1);
    let deadline = Arc::new(Mutex::new(Some(started + Duration::from_secs(5))));
    let observed = Arc::clone(&deadline);
    let publish = tokio::spawn(async move {
        for (offset, deadline) in [(1, Some(started + Duration::from_secs(8))), (2, None)] {
            sleep_until(started + Duration::from_secs(offset)).await;
            *observed.lock().unwrap() = deadline;
            sender.send(offset + 1).unwrap();
        }
    });
    let result = while_held(&mut revisions, || *deadline.lock().unwrap(), async {
        sleep_until(started + Duration::from_secs(4)).await;
        7u8
    })
    .await;
    publish.await.unwrap();
    assert_eq!(result, None);
    assert_eq!(Instant::now(), started + Duration::from_secs(2));

    let (sender, mut revisions) = watch::channel(1);
    drop(sender);
    let result = while_held(
        &mut revisions,
        || Some(started + Duration::from_secs(5)),
        std::future::pending::<u8>(),
    )
    .await;
    assert_eq!(result, None);
}

#[tokio::test(start_paused = true)]
async fn cached_receiver_rechecks_claim_placement_and_lease() {
    use cma_operation_runner::{
        fenced_timeout::Confirmed,
        receiver::{CachedReceiver, ReceiverIdentity},
    };
    use cma_sandbox_ops::worker::receiver_reuse::{take_initial_receiver, CachedReceiverRequest};
    use std::{cell::RefCell, sync::Mutex, time::Duration};
    use tokio::time::{advance, Instant};

    struct Receiver {
        handle: &'static str,
        valid_until: Instant,
    }

    fn identity(handle: &str) -> CachedReceiver<'_> {
        CachedReceiver {
            member: "owner",
            epoch: 7,
            sandbox: "parent",
            generation: 4,
            identity: ReceiverIdentity {
                runtime: handle,
                boot: "original-boot",
                home: "original-home",
            },
        }
    }

    let expected = "original-handle";
    let slot = Mutex::new(None);
    let lease = Duration::from_millis(251);
    fn observe(cached: &Receiver) -> (CachedReceiver<'_>, Instant) {
        (identity(cached.handle), cached.valid_until)
    }
    let request = |handle| CachedReceiverRequest {
        scope_epoch: 7,
        committed_parent: "parent",
        candidate_parent: "parent",
        requested: identity(handle),
    };
    for (requested, remaining) in [
        ("foreign-handle", lease),
        (expected, Duration::from_millis(250)),
    ] {
        *slot.lock().unwrap() = Some(Receiver {
            handle: expected,
            valid_until: Instant::now() + remaining,
        });
        let ignored = take_initial_receiver::<_, &'static str>(
            &slot,
            request(requested),
            observe,
            async { panic!("an ineligible cached receiver must leave the claim unpolled") },
            || panic!("an ineligible cached receiver must leave placement unread"),
        )
        .await
        .unwrap();
        assert!(ignored.is_none());
        assert_eq!(slot.lock().unwrap().as_ref().unwrap().handle, expected);
    }

    let valid_until = Instant::now() + Duration::from_nanos(250_000_001);
    *slot.lock().unwrap() = Some(Receiver {
        handle: expected,
        valid_until,
    });
    let returned = take_initial_receiver(
        &slot,
        request(expected),
        observe,
        async { Ok::<_, &'static str>(Confirmed::Applied(())) },
        || true,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (returned.handle, returned.valid_until),
        (expected, valid_until)
    );
    assert!(slot.lock().unwrap().is_none());

    for (claim, placed, elapsed, checked_placement, accepted) in [
        (
            Ok(Confirmed::StaleFence),
            true,
            Duration::ZERO,
            false,
            false,
        ),
        (
            Ok(Confirmed::Superseded),
            true,
            Duration::ZERO,
            false,
            false,
        ),
        (Err("store unavailable"), true, Duration::ZERO, false, false),
        (
            Ok(Confirmed::Applied(())),
            false,
            Duration::ZERO,
            true,
            false,
        ),
        (Ok(Confirmed::Applied(())), true, lease, true, false),
        (Ok(Confirmed::Applied(())), true, Duration::ZERO, true, true),
        (
            Ok(Confirmed::Replayed(())),
            true,
            Duration::ZERO,
            true,
            true,
        ),
    ] {
        let valid_until = Instant::now() + lease;
        *slot.lock().unwrap() = Some(Receiver {
            handle: expected,
            valid_until,
        });
        let calls = RefCell::new(Vec::new());
        let result = take_initial_receiver(
            &slot,
            request(expected),
            observe,
            async {
                assert!(slot.try_lock().unwrap().is_none());
                calls.borrow_mut().push("claim");
                advance(elapsed).await;
                claim
            },
            || {
                calls.borrow_mut().push("placement");
                placed
            },
        )
        .await;
        let returned =
            result.map(|receiver| receiver.map(|value| (value.handle, value.valid_until)));
        assert_eq!(
            returned,
            claim.map(|_| accepted.then_some((expected, valid_until)))
        );
        let expected_calls: &[&str] = if checked_placement {
            &["claim", "placement"]
        } else {
            &["claim"]
        };
        assert_eq!(*calls.borrow(), expected_calls);
        assert!(slot.lock().unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_placement_observes_the_original_scope() {
    use cma_sandbox_ops::worker::receiver_placement_observation::{
        observe_held_placement, observe_placement_loss,
    };
    use layer2_core::{
        agent_ownership::{ScopedCandidate, WorkScope},
        sandbox_shard_id, SandboxId,
    };
    use std::cell::RefCell;
    use std::time::Duration;
    use tokio::time::Instant;

    struct ExistingView {
        owner: Option<&'static str>,
        buckets: [u16; 1],
        deadline: Instant,
    }

    let now = Instant::now();
    let expiry = now + Duration::from_secs(3);
    let parent = SandboxId("sbx_fixture".into());
    let shard = sandbox_shard_id(parent.as_str());
    let candidate = ScopedCandidate {
        id: parent.clone(),
        sandbox_id: parent,
        shard_id: shard,
        placement_revision: 17,
    };
    let calls = RefCell::new(Vec::new());
    fn scope(view: &ExistingView) -> Option<WorkScope<'_>> {
        view.owner.map(|member| WorkScope {
            member_instance_id: member,
            protocol: 1,
            buckets: &view.buckets,
            placement_revision: 18,
        })
    }
    let snapshot = |sample, owner: Option<Option<&'static str>>| {
        assert_eq!(sample, now);
        calls.borrow_mut().push("snapshot");
        owner.map(|owner| ExistingView {
            owner,
            buckets: [shard],
            deadline: expiry,
        })
    };
    let deadline = |view: &ExistingView| {
        calls.borrow_mut().push("deadline");
        view.deadline
    };

    for (observed, expected, steps) in [
        (None, None, &["snapshot"][..]),
        (Some(None), None, &["snapshot", "scope", "deadline"][..]),
        (
            Some(Some("foreign")),
            None,
            &["snapshot", "scope", "deadline"][..],
        ),
        (
            Some(Some("member")),
            Some(expiry),
            &["snapshot", "scope", "deadline"][..],
        ),
    ] {
        assert_eq!(
            observe_held_placement(
                |sample| snapshot(sample, observed),
                |view| {
                    calls.borrow_mut().push("scope");
                    scope(view)
                },
                deadline,
                &candidate,
                "member"
            ),
            expected,
        );
        assert_eq!(calls.replace(Vec::new()).as_slice(), steps);
    }
    for (observed, expected, steps) in [
        (None, "placement expired or withdrawn", &["snapshot"][..]),
        (
            Some(None),
            "placement expired or withdrawn",
            &["snapshot", "scope"][..],
        ),
        (
            Some(Some("foreign")),
            "shard left the lease member",
            &["snapshot", "scope"][..],
        ),
        (
            Some(Some("member")),
            "placement deadline passed or its watch closed",
            &["snapshot", "scope"][..],
        ),
    ] {
        assert_eq!(
            observe_placement_loss(
                |sample| snapshot(sample, observed),
                |view| {
                    calls.borrow_mut().push("scope");
                    scope(view)
                },
                &candidate,
                "member"
            ),
            expected,
        );
        assert_eq!(calls.replace(Vec::new()).as_slice(), steps);
    }
}

#[tokio::test(start_paused = true)]
async fn displacement_rechecks_the_live_scope_before_releasing() {
    use cma_operation_runner::receiver::DisplacedClaimAction;
    use cma_sandbox_ops::worker::receiver_placement_observation::observe_displaced_claim;
    use layer2_core::{
        agent_ownership::WorkScope,
        sandbox::lifecycle::{MajorOpKind, SandboxStatus},
    };
    use std::cell::RefCell;
    use tokio::time::Instant;

    let now = Instant::now();
    let calls = RefCell::new(Vec::new());
    for (placed, member, expected, observed) in [
        (
            true,
            "owner",
            DisplacedClaimAction::Ignore,
            &["original"][..],
        ),
        (
            false,
            "owner",
            DisplacedClaimAction::Wake,
            &["original", "snapshot", "scope"][..],
        ),
        (
            false,
            "successor",
            DisplacedClaimAction::ReleaseThenWake(SandboxStatus::Reviving),
            &["original", "snapshot", "scope"][..],
        ),
    ] {
        let actual = observe_displaced_claim(
            || {
                calls.borrow_mut().push("original");
                placed
            },
            |sample| {
                assert_eq!(sample, now);
                calls.borrow_mut().push("snapshot");
                Some(member)
            },
            |member| {
                calls.borrow_mut().push("scope");
                Some(WorkScope {
                    member_instance_id: member,
                    protocol: 1,
                    buckets: &[11],
                    placement_revision: 2,
                })
            },
            "owner",
            11,
            MajorOpKind::ReviveSandbox,
        );
        match (actual, expected) {
            (DisplacedClaimAction::Ignore, DisplacedClaimAction::Ignore)
            | (DisplacedClaimAction::Wake, DisplacedClaimAction::Wake) => {}
            (
                DisplacedClaimAction::ReleaseThenWake(left),
                DisplacedClaimAction::ReleaseThenWake(right),
            ) => assert_eq!(left, right),
            _ => panic!("wrong displacement disposition"),
        }
        assert_eq!(calls.replace(Vec::new()).as_slice(), observed);
    }
}

#[tokio::test]
async fn displacement_finishes_release_before_waking_discovery() {
    use cma_operation_runner::receiver::DisplacedClaimAction;
    use cma_sandbox_domain::status::SandboxStatus;
    use cma_sandbox_ops::worker::receiver_acquisition::settle_displaced_receiver;
    use std::cell::RefCell;

    for (action, expected) in [
        (DisplacedClaimAction::Ignore, &[][..]),
        (DisplacedClaimAction::Wake, &["wake"][..]),
        (
            DisplacedClaimAction::ReleaseThenWake(SandboxStatus::Reviving),
            &["release", "released", "wake"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        settle_displaced_receiver(
            action,
            |status| {
                let calls = &calls;
                async move {
                    assert_eq!(status, SandboxStatus::Reviving);
                    calls.borrow_mut().push("release");
                    tokio::task::yield_now().await;
                    calls.borrow_mut().push("released");
                }
            },
            || calls.borrow_mut().push("wake"),
        )
        .await;
        assert_eq!(calls.into_inner().as_slice(), expected);
    }
}

#[tokio::test]
async fn receiver_refresh_keeps_effect_order_and_readback() {
    use cma_operation_runner::receiver::ReceiverGrantRefresh::{RefreshPlacement, RenewOperation};
    use cma_sandbox_ops::worker::{
        receiver_acquisition::refresh_receiver_grants,
        receiver_acquisition_rules::{OperationGrantRenewal, ReceiverRefreshProgress::*},
    };
    use std::{cell::RefCell, future::ready};

    for (refreshes, renewal, placed, expected, final_claim, order) in [
        (
            [None, None],
            Ok(OperationGrantRenewal::AtDeadline),
            None,
            Ok(Some(KeepClock)),
            7,
            &[][..],
        ),
        (
            [Some(RenewOperation), None],
            Ok(OperationGrantRenewal::AtDeadline),
            None,
            Ok(Some(ResampleClock)),
            7,
            &["renew"][..],
        ),
        (
            [None, Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::AtDeadline),
            Some(true),
            Ok(Some(Readback)),
            7,
            &["placement"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::AtDeadline),
            Some(true),
            Ok(Some(Readback)),
            7,
            &["renew", "placement"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::AtDeadline),
            Some(false),
            Ok(Some(ResampleClock)),
            7,
            &["renew", "placement"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::Renewed(19)),
            Some(false),
            Ok(Some(Readback)),
            19,
            &["renew", "placement"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::Renewed(23)),
            None,
            Ok(None),
            23,
            &["renew", "placement"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Ok(OperationGrantRenewal::Mismatch),
            Some(true),
            Ok(None),
            7,
            &["renew"][..],
        ),
        (
            [Some(RenewOperation), Some(RefreshPlacement)],
            Err("renew unavailable"),
            Some(true),
            Err("renew unavailable"),
            7,
            &["renew"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let mut claim = 7;
        let mut renewal = Some(renewal);
        let actual = refresh_receiver_grants(
            refreshes,
            &mut claim,
            |prior| {
                assert_eq!(prior, 7);
                calls.borrow_mut().push("renew");
                ready(renewal.take().expect("one renew call"))
            },
            || {
                calls.borrow_mut().push("placement");
                ready(placed)
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(claim, final_claim);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[tokio::test]
async fn receiver_challenge_requires_the_committed_plan_and_authority() {
    use cma_operation_runner::receiver::ReceiverGrantPlan;
    use cma_sandbox_ops::worker::receiver_acquisition::challenge_receiver;
    use std::cell::RefCell;

    for (plan, observed, expected, order) in [
        (ReceiverGrantPlan::Refuse, Ok(Some(31)), Ok(None), &[][..]),
        (
            ReceiverGrantPlan::CheckAgain {
                refreshes: [None, None],
            },
            Ok(Some(31)),
            Ok(None),
            &[][..],
        ),
        (
            ReceiverGrantPlan::Challenge,
            Ok(None),
            Ok(None),
            &["challenge"][..],
        ),
        (
            ReceiverGrantPlan::Challenge,
            Err("Store unavailable"),
            Err("Store unavailable"),
            &["challenge"][..],
        ),
        (
            ReceiverGrantPlan::Challenge,
            Ok(Some(29)),
            Ok(None),
            &["challenge", "authority"][..],
        ),
        (
            ReceiverGrantPlan::Challenge,
            Ok(Some(31)),
            Ok(Some(31)),
            &["challenge", "authority"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = challenge_receiver(
            plan,
            async {
                calls.borrow_mut().push("challenge");
                tokio::task::yield_now().await;
                observed
            },
            |authority| {
                calls.borrow_mut().push("authority");
                *authority == 31
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_grant_refresh_keeps_exact_placement_expiry() {
    use cma_sandbox_ops::worker::receiver_acquisition::refresh_grant_placement;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::Instant;

    let start = Instant::now();
    let prior = start + Duration::from_secs(3);
    for (refreshed, expiry, expected, order) in [
        (false, None, Some(false), &["refresh"][..]),
        (true, None, None, &["refresh", "observe"][..]),
        (
            true,
            Some(prior - Duration::from_nanos(1)),
            Some(false),
            &["refresh", "observe"][..],
        ),
        (true, Some(prior), Some(false), &["refresh", "observe"][..]),
        (
            true,
            Some(prior + Duration::from_nanos(1)),
            Some(true),
            &["refresh", "observe"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let before_refresh = Instant::now();
        let observed = refresh_grant_placement(
            prior,
            async {
                calls.borrow_mut().push("refresh");
                tokio::time::advance(Duration::from_millis(1)).await;
                refreshed
            },
            |sample| {
                assert_eq!(sample, before_refresh + Duration::from_millis(1));
                calls.borrow_mut().push("observe");
                expiry
            },
        )
        .await;
        assert_eq!(observed, expected);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[test]
fn receiver_acquisition_checks_the_parent_and_durable_operation() {
    use cma_sandbox_domain::lease::MajorOpKind::{PauseSandbox, RetireSandbox, ReviveSandbox};
    use cma_sandbox_ops::worker::receiver_acquisition_rules::{
        receiver_candidate_parent, receiver_operation_admitted,
    };

    use cma_sandbox_domain::placement::{ScopedCandidate, WorkScope};
    use cma_sandbox_ops::worker::receiver_placement_observation::receiver_candidate_in_scope;
    use layer2_core::{sandbox_shard_id, SandboxId};

    let parent = SandboxId("sbx_first".into());
    let shard = sandbox_shard_id(parent.as_str());
    let buckets = [shard];
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &buckets,
        placement_revision: 3,
    };
    let mut candidate = ScopedCandidate {
        id: parent.clone(),
        sandbox_id: parent.clone(),
        shard_id: shard,
        placement_revision: 3,
    };
    assert!(receiver_candidate_in_scope(&scope, &candidate));
    candidate.id = SandboxId("sbx_second".into());
    assert!(!receiver_candidate_in_scope(&scope, &candidate));
    candidate.id = parent;
    assert!(!receiver_candidate_in_scope(
        &WorkScope {
            buckets: &[],
            ..scope
        },
        &candidate,
    ));
    candidate.placement_revision = 2;
    assert!(!receiver_candidate_in_scope(&scope, &candidate));
    candidate.placement_revision = 3;
    candidate.shard_id = shard.wrapping_add(1);
    assert!(!receiver_candidate_in_scope(
        &WorkScope {
            buckets: &[candidate.shard_id],
            ..scope
        },
        &candidate,
    ));

    assert!(receiver_candidate_parent("sbx_first", "sbx_first"));
    assert!(!receiver_candidate_parent("sbx_first", "sbx_second"));
    assert!(receiver_operation_admitted(
        Some("op_a"),
        "op_a",
        ReviveSandbox
    ));
    assert!(!receiver_operation_admitted(
        Some("op_b"),
        "op_a",
        ReviveSandbox
    ));
    assert!(receiver_operation_admitted(None, "op_a", PauseSandbox));
    assert!(!receiver_operation_admitted(None, "op_a", RetireSandbox));
    assert!(!receiver_operation_admitted(
        Some("op_a"),
        "op_a",
        RetireSandbox
    ));
}

#[tokio::test]
async fn receiver_confirmation_checks_placement_after_a_committed_claim() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::receiver_acquisition::confirm_placed_receiver;
    use std::cell::RefCell;

    for (confirmation, placement, expected, order) in [
        (
            Ok(Confirmed::Applied(())),
            true,
            Ok(true),
            &["confirm", "placement"][..],
        ),
        (
            Ok(Confirmed::Replayed(())),
            false,
            Ok(false),
            &["confirm", "placement"][..],
        ),
        (Ok(Confirmed::StaleFence), true, Ok(false), &["confirm"][..]),
        (Ok(Confirmed::Superseded), true, Ok(false), &["confirm"][..]),
        (
            Err("unavailable"),
            true,
            Err("unavailable"),
            &["confirm"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = confirm_placed_receiver(
            async {
                calls.borrow_mut().push("confirm");
                tokio::task::yield_now().await;
                confirmation
            },
            || {
                calls.borrow_mut().push("placement");
                placement
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn provider_window_requires_placement_and_a_live_exact_deadline() {
    use cma_sandbox_ops::worker::{
        receiver_acquisition::{current_provider_window, observe_provider_window},
        receiver_acquisition_rules::stopped_provider_window,
    };
    use std::{cell::Cell, time::Duration};
    use tokio::time::{advance, Instant};

    let sampled = Instant::now();
    let until = sampled + Duration::from_millis(12);
    assert_eq!(observe_provider_window(sampled, 12, || true), Some(until));
    assert_eq!(observe_provider_window(sampled, 12, || false), None);
    let observed = Cell::new(false);
    if sampled
        .checked_add(Duration::from_millis(u64::MAX))
        .is_none()
    {
        assert_eq!(
            observe_provider_window(sampled, u64::MAX, || {
                observed.set(true);
                true
            }),
            None
        );
        assert!(!observed.get());
    }
    assert_eq!(stopped_provider_window(Some(until), false), Some(until));
    assert_eq!(stopped_provider_window(Some(until), true), None);
    assert_eq!(stopped_provider_window::<Instant>(None, false), None);

    advance(Duration::from_millis(12) - Duration::from_nanos(1)).await;
    assert!(current_provider_window(until, || true));
    assert!(!current_provider_window(until, || false));
    advance(Duration::from_nanos(1)).await;
    assert!(!current_provider_window(until, || true));
    assert_eq!(observe_provider_window(sampled, 12, || true), None);
}

#[tokio::test(start_paused = true)]
async fn provider_entry_reads_only_its_selected_deadline() {
    use cma_operation_runner::receiver::ProviderEntry;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::observe_provider_entry,
        receiver_acquisition_rules::ObservedProviderEntry,
    };
    use std::{cell::Cell, time::Duration};
    use tokio::time::Instant;

    let now = Instant::now();
    let future = now + Duration::from_nanos(1);
    let replay = now + Duration::from_millis(31);
    for (entry, readback, expected, probe) in [
        (
            ProviderEntry::CheckStopped(future, 17),
            None,
            Some((future, Some(17))),
            false,
        ),
        (ProviderEntry::CheckStopped(now, 17), None, None, false),
        (
            ProviderEntry::CheckUnpublished(future),
            None,
            Some((future, None)),
            false,
        ),
        (ProviderEntry::CheckUnpublished(now), None, None, false),
        (
            ProviderEntry::ReadReplayPlacement,
            Some(replay),
            Some((replay, None)),
            true,
        ),
        (ProviderEntry::ReadReplayPlacement, None, None, true),
        (ProviderEntry::Refuse, Some(replay), None, false),
    ] {
        let read = Cell::new(false);
        let actual = observe_provider_entry(entry, || {
            read.set(true);
            readback
        });
        match actual {
            ObservedProviderEntry::Enter { deadline, stopped } => {
                assert_eq!(Some((deadline, stopped)), expected)
            }
            ObservedProviderEntry::Refuse => assert_eq!(expected, None),
            ObservedProviderEntry::ChallengeReceiver => panic!("unexpected challenge"),
        }
        assert_eq!(read.get(), probe);
    }
    assert!(matches!(
        observe_provider_entry(ProviderEntry::<Instant, i32>::ChallengeReceiver, || panic!(
            "replay read on challenge"
        )),
        ObservedProviderEntry::ChallengeReceiver
    ));
}

#[tokio::test]
async fn receiver_rollback_uses_the_selected_fence_and_reread() {
    use cma_operation_runner::{
        fenced_timeout::{Confirmed, RollbackCause},
        receiver::ReceiverRollbackPlan,
    };
    use cma_sandbox_ops::worker::{
        receiver_acquisition::enter_receiver_rollback,
        receiver_acquisition_rules::ReceiverRollbackEntry,
    };
    use std::cell::RefCell;

    for (plan, placed, observed, expected, order) in [
        (
            ReceiverRollbackPlan::Continue,
            true,
            Ok(Confirmed::StaleFence),
            Ok(ReceiverRollbackEntry::Continue),
            &[][..],
        ),
        (
            ReceiverRollbackPlan::ReadClock,
            true,
            Ok(Confirmed::StaleFence),
            Ok(ReceiverRollbackEntry::Continue),
            &[][..],
        ),
        (
            ReceiverRollbackPlan::FenceDeadline,
            false,
            Ok(Confirmed::StaleFence),
            Ok(ReceiverRollbackEntry::Refuse),
            &["placement"][..],
        ),
        (
            ReceiverRollbackPlan::FenceDeadline,
            true,
            Ok(Confirmed::Superseded),
            Ok(ReceiverRollbackEntry::Refuse),
            &["placement", "deadline"][..],
        ),
        (
            ReceiverRollbackPlan::FenceDeadline,
            true,
            Ok(Confirmed::Applied(RollbackCause::Deadline)),
            Ok(ReceiverRollbackEntry::Reread {
                discard_clock: true,
            }),
            &["placement", "deadline"][..],
        ),
        (
            ReceiverRollbackPlan::CheckPredecessorIssuance,
            true,
            Ok(Confirmed::StaleFence),
            Ok(ReceiverRollbackEntry::Continue),
            &["placement", "issuance"][..],
        ),
        (
            ReceiverRollbackPlan::CheckPredecessorIssuance,
            true,
            Ok(Confirmed::Replayed(RollbackCause::CreateCredentialExpiry)),
            Ok(ReceiverRollbackEntry::Reread {
                discard_clock: false,
            }),
            &["placement", "issuance"][..],
        ),
        (
            ReceiverRollbackPlan::CheckPredecessorIssuance,
            true,
            Err("Store unavailable"),
            Err("Store unavailable"),
            &["placement", "issuance"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = enter_receiver_rollback(
            plan,
            || {
                calls.borrow_mut().push("placement");
                placed
            },
            async {
                calls.borrow_mut().push("deadline");
                observed
            },
            async {
                calls.borrow_mut().push("issuance");
                observed
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[test]
fn receiver_provider_qualification_keeps_raw_results_and_witnesses() {
    use cma_operation_runner::fenced_timeout::{image_recovery::ImageRecoveryFailure, PhaseBError};
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::worker::receiver_acquisition_rules::{
        bound_receiver_witness, stopped_provider_observation, undispatched_create_witness,
    };

    for (observed, expected) in [
        (Ok(None), Ok(Some(None))),
        (Ok(Some(37)), Ok(Some(Some(37)))),
        (Err(PhaseBError::CustodyLost), Ok(None)),
        (Err(PhaseBError::RetryAfter(2)), Ok(None)),
        (
            Err(PhaseBError::RetryNativeHomeAt {
                ready_at: 9,
                class: Some("pending"),
            }),
            Ok(None),
        ),
        (
            Err(PhaseBError::Fatal),
            Err(ImageRecoveryFailure::ProviderFinalityMissing),
        ),
        (
            Err(PhaseBError::CreateCredentialExpiry),
            Err(ImageRecoveryFailure::ProviderFinalityMissing),
        ),
        (
            Err(PhaseBError::RetainedRuntimeUnverified),
            Err(ImageRecoveryFailure::RetainedRuntimeUnverified),
        ),
    ] {
        assert_eq!(stopped_provider_observation(observed), expected);
    }
    assert_eq!(
        bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::Executing),
        Some("custody_confirmed")
    );
    assert_eq!(
        bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback),
        None
    );
    assert_eq!(
        bound_receiver_witness(MajorOpKind::ReviveSandbox, OpExecPhase::Executing),
        None
    );
    assert_eq!(
        undispatched_create_witness(OpExecPhase::Executing),
        Some("undispatched_create_confirmed")
    );
    assert_eq!(
        undispatched_create_witness(OpExecPhase::FencingRollback),
        None
    );
}

#[test]
fn receiver_grant_keeps_the_admitted_revision_and_canonical_shard() {
    use cma_sandbox_domain::placement::WorkScope;
    use cma_sandbox_ops::worker::receiver_acquisition_rules::receiver_grant_in_scope;
    use cma_sandbox_ops::worker::receiver_placement_observation::receiver_grant_placement_matches;
    use layer2_core::{agent_ownership::ScopedCandidate, sandbox_shard_id, SandboxId};

    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[7, 9],
        placement_revision: 3,
    };
    assert!(receiver_grant_in_scope(&scope, 3, 3, 7, 7));
    assert!(receiver_grant_in_scope(&scope, 3, 3, 9, 9));
    assert!(!receiver_grant_in_scope(&scope, 2, 3, 7, 7));
    assert!(!receiver_grant_in_scope(&scope, 3, 2, 7, 7));
    assert!(!receiver_grant_in_scope(&scope, 3, 3, 7, 9));
    assert!(!receiver_grant_in_scope(&scope, 3, 3, 8, 8));
    assert!(!receiver_grant_in_scope(
        &WorkScope {
            buckets: &[],
            ..scope
        },
        3,
        3,
        7,
        7
    ));

    let parent = SandboxId("sbx_grant_fixture".into());
    let shard = sandbox_shard_id(parent.as_str());
    let buckets = [shard];
    let mut candidate = ScopedCandidate {
        id: parent.clone(),
        sandbox_id: parent,
        shard_id: shard,
        placement_revision: 3,
    };
    let observed = || WorkScope {
        buckets: &buckets,
        ..scope
    };
    assert!(!receiver_grant_placement_matches(None, &scope, &candidate));
    assert!(receiver_grant_placement_matches(
        Some(observed()),
        &scope,
        &candidate
    ));
    assert!(!receiver_grant_placement_matches(
        Some(WorkScope {
            placement_revision: 4,
            ..observed()
        }),
        &scope,
        &candidate,
    ));
    candidate.shard_id = shard.wrapping_add(1);
    let foreign_buckets = [candidate.shard_id];
    assert!(!receiver_grant_placement_matches(
        Some(WorkScope {
            buckets: &foreign_buckets,
            ..observed()
        }),
        &scope,
        &candidate,
    ));
}

#[tokio::test]
async fn receiver_reclaim_reads_and_writes_only_the_selected_route() {
    use cma_operation_runner::{fenced_timeout::Confirmed, receiver::WorkerReclaim};
    use cma_sandbox_ops::worker::receiver_acquisition::reclaim_receiver;
    use std::cell::RefCell;

    async fn record<T>(calls: &RefCell<Vec<&'static str>>, step: &'static str, result: T) -> T {
        calls.borrow_mut().push(step);
        result
    }
    let cases = [
        (
            WorkerReclaim::Expired,
            Ok(true),
            Ok(Confirmed::Applied(17)),
            Ok(Some(17)),
            &["expired"][..],
        ),
        (
            WorkerReclaim::Unclaimed,
            Ok(true),
            Ok(Confirmed::Replayed(23)),
            Ok(Some(23)),
            &["unclaimed"][..],
        ),
        (
            WorkerReclaim::AfterTermination,
            Ok(true),
            Ok(Confirmed::Replayed(31)),
            Ok(Some(31)),
            &["terminated", "takeover"][..],
        ),
        (
            WorkerReclaim::AfterTermination,
            Ok(false),
            Ok(Confirmed::Applied(99)),
            Ok(None),
            &["terminated"][..],
        ),
        (
            WorkerReclaim::AfterTermination,
            Err("termination read"),
            Ok(Confirmed::Applied(99)),
            Err("termination read"),
            &["terminated"][..],
        ),
        (
            WorkerReclaim::AfterTermination,
            Ok(true),
            Ok(Confirmed::StaleFence),
            Ok(None),
            &["terminated", "takeover"][..],
        ),
        (
            WorkerReclaim::Unclaimed,
            Ok(true),
            Ok(Confirmed::Superseded),
            Ok(None),
            &["unclaimed"][..],
        ),
        (
            WorkerReclaim::Expired,
            Ok(true),
            Err("expired write"),
            Err("expired write"),
            &["expired"][..],
        ),
    ];
    for (source, termination, result, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let probe = |name| record(&calls, name, result);
        let actual = reclaim_receiver(
            source,
            probe("expired"),
            probe("unclaimed"),
            record(&calls, "terminated", termination),
            probe("takeover"),
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner().as_slice(), order);
    }
}

#[tokio::test]
async fn worker_lease_execution_keeps_the_selected_claim_and_clock() {
    use cma_operation_runner::receiver::{WorkerLeaseAcquisition as Plan, WorkerReclaim};
    use cma_sandbox_ops::worker::{
        receiver_acquisition::acquire_worker_lease,
        receiver_acquisition_rules::OperationGrantRenewal as Renewal,
    };
    use std::{cell::RefCell, future::ready};
    use tokio::time::Instant;

    let sampled = (100, Instant::now());
    let cases = [
        (Plan::Yield, Ok(Renewal::Mismatch), Ok(None), &[][..]),
        (
            Plan::ReleaseDisplaced,
            Ok(Renewal::Mismatch),
            Ok(None),
            &["release"][..],
        ),
        (
            Plan::EpochExhausted,
            Ok(Renewal::Mismatch),
            Err("exhausted"),
            &[][..],
        ),
        (
            Plan::Keep,
            Ok(Renewal::Mismatch),
            Ok(Some((17, Some(sampled)))),
            &[][..],
        ),
        (
            Plan::Reclaim {
                epoch: 9,
                source: WorkerReclaim::AfterTermination,
            },
            Ok(Renewal::Mismatch),
            Ok(Some((23, None))),
            &["reclaim"][..],
        ),
        (
            Plan::Renew,
            Ok(Renewal::Renewed(31)),
            Ok(Some((31, None))),
            &["renew"][..],
        ),
        (
            Plan::Renew,
            Ok(Renewal::AtDeadline),
            Ok(Some((17, None))),
            &["renew"][..],
        ),
        (Plan::Renew, Ok(Renewal::Mismatch), Ok(None), &["renew"][..]),
        (
            Plan::Renew,
            Err("unavailable"),
            Err("unavailable"),
            &["renew"][..],
        ),
    ];
    for (plan, renewal, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let actual = acquire_worker_lease(
            plan,
            17,
            sampled,
            |claim| {
                let calls = &calls;
                async move {
                    assert_eq!(claim, 17);
                    calls.borrow_mut().push("release");
                }
            },
            |claim, epoch, source| {
                assert_eq!(claim, 17);
                assert_eq!(epoch, 9);
                assert!(matches!(source, WorkerReclaim::AfterTermination));
                calls.borrow_mut().push("reclaim");
                ready(Ok(Some(23)))
            },
            |claim| {
                assert_eq!(claim, 17);
                calls.borrow_mut().push("renew");
                ready(renewal)
            },
            "exhausted",
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn receiver_admission_observes_only_an_eligible_provider() {
    use cma_sandbox_domain::lease::MajorOpKind::{PauseSandbox, RetireSandbox, ReviveSandbox};
    use cma_sandbox_ops::worker::{
        receiver_acquisition::observe_receiver_operation_support,
        receiver_acquisition_rules::receiver_qualification_displaced,
    };
    use std::cell::Cell;

    for (expected, kind, supports, accepted, expected_calls) in [
        (Some("foreign"), ReviveSandbox, true, false, 0),
        (Some("current"), RetireSandbox, true, false, 0),
        (None, PauseSandbox, false, false, 1),
        (Some("current"), ReviveSandbox, true, true, 1),
    ] {
        let calls = Cell::new(0);
        let actual = observe_receiver_operation_support(expected, "current", kind, |observed| {
            assert_eq!(observed, kind);
            calls.set(calls.get() + 1);
            supports
        });
        assert_eq!(actual, accepted);
        assert_eq!(calls.get(), expected_calls);
    }
    assert!(!receiver_qualification_displaced(&Ok::<_, &str>(Some(17))));
    assert!(receiver_qualification_displaced(&Ok::<Option<u64>, &str>(
        None
    )));
    assert!(receiver_qualification_displaced(&Err::<Option<u64>, _>(
        "unavailable"
    )));
}

#[tokio::test(start_paused = true)]
async fn stopped_source_precedes_replay_and_preserves_provider_refusals() {
    use cma_operation_runner::fenced_timeout::{image_recovery::ImageRecoveryFailure, PhaseBError};
    use cma_sandbox_ops::worker::{
        receiver_acquisition::qualify_provider_entry,
        receiver_acquisition_rules::ObservedProviderEntry as Entry,
    };
    use std::{cell::RefCell, future::ready, time::Duration};
    use tokio::time::Instant;

    let start = Instant::now();
    let original = start + Duration::from_secs(2);
    let replay = start + Duration::from_secs(3);
    let cases = [
        (
            Some(original),
            false,
            true,
            Ok(Some(37)),
            Ok(Entry::Enter {
                deadline: original,
                stopped: Some(37),
            }),
            &["probe"][..],
        ),
        (
            Some(original),
            false,
            true,
            Ok(None),
            Ok(Entry::Enter {
                deadline: replay,
                stopped: None,
            }),
            &["probe", "replay"][..],
        ),
        (
            Some(original),
            false,
            true,
            Err(PhaseBError::CustodyLost),
            Ok(Entry::Refuse),
            &["probe"][..],
        ),
        (
            Some(original),
            false,
            true,
            Err(PhaseBError::RetainedRuntimeUnverified),
            Err(ImageRecoveryFailure::RetainedRuntimeUnverified),
            &["probe"][..],
        ),
        (
            Some(original),
            false,
            true,
            Err(PhaseBError::Fatal),
            Err(ImageRecoveryFailure::ProviderFinalityMissing),
            &["probe"][..],
        ),
        (
            Some(original),
            true,
            false,
            Ok(None),
            Ok(Entry::Enter {
                deadline: original,
                stopped: None,
            }),
            &[][..],
        ),
        (
            Some(start),
            false,
            false,
            Ok(Some(37)),
            Ok(Entry::Refuse),
            &["probe"][..],
        ),
        (
            None,
            false,
            true,
            Ok(None),
            Ok(Entry::Enter {
                deadline: replay,
                stopped: None,
            }),
            &["replay"][..],
        ),
        (
            None,
            false,
            false,
            Ok(None),
            Ok(Entry::ChallengeReceiver),
            &[][..],
        ),
    ];
    for (until, unpublished, replayed, stopped, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let observed = qualify_provider_entry::<_, (), (), _>(
            until,
            unpublished,
            replayed,
            |deadline| {
                calls.borrow_mut().push("probe");
                assert_eq!(Some(deadline), until);
                ready(stopped)
            },
            || {
                calls.borrow_mut().push("replay");
                Some(replay)
            },
        )
        .await;
        match (observed, expected) {
            (
                Ok(Entry::Enter { deadline, stopped }),
                Ok(Entry::Enter {
                    deadline: expected_deadline,
                    stopped: expected_stopped,
                }),
            ) => assert_eq!((deadline, stopped), (expected_deadline, expected_stopped)),
            (Ok(Entry::Refuse), Ok(Entry::Refuse))
            | (Ok(Entry::ChallengeReceiver), Ok(Entry::ChallengeReceiver)) => {}
            (Err(error), Err(expected)) => assert_eq!(error, expected),
            _ => panic!("provider entry differed from the recorded route"),
        }
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn dispatch_selection_carries_only_the_selected_evidence() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::worker::receiver_acquisition_rules::{
        receiver_dispatch, ReceiverDispatch, ReceiverDispatchSource as Source,
    };

    let provider = receiver_dispatch::<u64, u64, u64>(
        Source::Provider {
            deadline: 17,
            stopped: Some(23),
        },
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
    );
    assert_eq!(
        provider,
        ReceiverDispatch {
            deadline: 17,
            stopped: Some(23),
            receiver: None,
            witness: None,
        }
    );
    for (kind, phase, witness) in [
        (
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            Some("custody_confirmed"),
        ),
        (
            MajorOpKind::PauseSandbox,
            OpExecPhase::FencingRollback,
            None,
        ),
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing, None),
    ] {
        let bound = receiver_dispatch::<u64, u64, u64>(
            Source::Bound {
                deadline: 37,
                receiver: 43,
            },
            kind,
            phase,
        );
        assert_eq!(
            bound,
            ReceiverDispatch {
                deadline: 37,
                stopped: None,
                receiver: Some(43),
                witness,
            }
        );
    }
    for (phase, witness) in [
        (
            OpExecPhase::Executing,
            Some("undispatched_create_confirmed"),
        ),
        (OpExecPhase::FencingRollback, None),
    ] {
        let create = receiver_dispatch::<u64, u64, u64>(
            Source::UndispatchedCreate { deadline: 61 },
            MajorOpKind::ProvisionSandbox,
            phase,
        );
        assert_eq!(
            create,
            ReceiverDispatch {
                deadline: 61,
                stopped: None,
                receiver: None,
                witness,
            }
        );
    }
}
