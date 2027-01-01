use cma_operation_runner::{
    fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
    receiver::{ReceiverClaim, ReceiverIdentity, ReceiverQuiescence},
};
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_ops::receiver_incarnation::resolve_receiver_server_clock;
use cma_sandbox_ops::receiver_incarnation_rules::*;
use layer2_core::SandboxId;

#[tokio::test(start_paused = true)]
async fn receiver_clock_caches_only_a_successful_server_observation() {
    use std::time::Duration;
    use tokio::time::{sleep, Instant};

    let mut cache = None;
    let unavailable = resolve_receiver_server_clock(&mut cache, async { Err("offline") }).await;
    assert_eq!(unavailable, Err("offline"));
    assert_eq!(cache, None);

    let before = Instant::now();
    let sampled = resolve_receiver_server_clock(&mut cache, async {
        sleep(Duration::from_millis(9)).await;
        Ok::<_, &str>(417)
    })
    .await
    .unwrap();
    assert_eq!(sampled, (417, before));
    assert_eq!(cache, Some(sampled));
    assert!(Instant::now().duration_since(before) >= Duration::from_millis(9));
    let cached = resolve_receiver_server_clock::<&str>(&mut cache, async {
        panic!("cached receiver clock polled the Store again")
    })
    .await;
    assert_eq!(cached, Ok(sampled));
    assert_eq!(cache, Some(sampled));
}

fn lease(origin: Option<u64>, expiry: i64) -> ActiveOpLease {
    serde_json::from_value(serde_json::json!({
        "op_id": "revive:fixture",
        "op_kind": "revive_sandbox",
        "op_fence": 7,
        "admitted_fence": origin,
        "owner_member": "member-one",
        "lease_until_ms": expiry,
        "deadline_at_ms": 500,
        "phase": "executing"
    }))
    .unwrap()
}

fn context(lease: ActiveOpLease, epoch: u64) -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sbx_authority".to_owned()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: epoch,
        runtime_generation: 1,
        attempt: 2,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-old".to_owned(),
            boot_id: "boot-one".to_owned(),
            home_identity: "home-one".to_owned(),
        },
    }
}

#[test]
fn worker_execution_requires_the_exact_lease_holder() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::receiver_acquisition_rules::worker_execution_owner;

    let claim = context(lease(Some(7), 300), 2);
    assert!(worker_execution_owner(&claim.lease, "member-one"));
    for other in ["member-two", "member-one-a", "Member-one", ""] {
        assert!(!worker_execution_owner(&claim.lease, other));
    }
    let mut rollback = claim.lease;
    rollback.phase = OpExecPhase::FencingRollback;
    assert!(worker_execution_owner(&rollback, "member-one"));
    assert!(!worker_execution_owner(&rollback, "member-two"));
}

#[tokio::test]
async fn worker_execution_confirms_only_unscoped_claims() {
    use std::{cell::Cell, future::Ready};

    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};
    use cma_sandbox_ops::worker::receiver_claim::confirm_worker_execution;

    assert_eq!(
        confirm_worker_execution(None::<Ready<Result<Confirmed<()>, &str>>>).await,
        Ok(None)
    );
    for (readback, expected) in [
        (Ok(Confirmed::Applied(())), Ok(None)),
        (Ok(Confirmed::Replayed(())), Ok(None)),
        (Ok(Confirmed::StaleFence), Ok(Some(Outcome::StaleFence))),
        (Ok(Confirmed::Superseded), Ok(Some(Outcome::Superseded))),
        (Err("original Store failure"), Err("original Store failure")),
    ] {
        let reads = Cell::new(0);
        assert_eq!(
            confirm_worker_execution(Some(async {
                reads.set(reads.get() + 1);
                readback
            }))
            .await,
            expected
        );
        assert_eq!(reads.get(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn standalone_execution_keeps_renewal_and_dispatch_results() {
    use std::{future, sync::Mutex, time::Duration};

    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};
    use cma_sandbox_ops::worker::{
        numbered_execution::run_standalone_execution,
        receiver_acquisition_rules::standalone_execution_allowed,
    };
    use tokio::time::{sleep, Instant};

    for (renewable, test, allowed) in [
        (false, false, true),
        (false, true, true),
        (true, false, false),
        (true, true, true),
    ] {
        assert_eq!(standalone_execution_allowed(renewable, test), allowed);
    }

    let admitted = context(lease(Some(7), 300), 2);
    let result = run_standalone_execution(
        admitted.clone(),
        Box::pin(async {
            sleep(Duration::from_millis(1999)).await;
            Err::<Outcome, _>("dispatch failed")
        }),
        &(),
        |_, _| -> futures_util::future::BoxFuture<'_, Result<_, &str>> {
            panic!("dispatch finished before the renewal wait")
        },
    )
    .await;
    assert_eq!(result, Ok(Err("dispatch failed")));

    let applied = lease(Some(7), 390);
    let replayed = lease(Some(7), 470);
    for (last, expected) in [
        (Ok(Confirmed::StaleFence), Ok(Ok(Outcome::StaleFence))),
        (Ok(Confirmed::Superseded), Ok(Ok(Outcome::Superseded))),
        (Err("server clock unavailable"), Err("server clock unavailable")),
    ] {
        let start = Instant::now();
        let recorder = (
            Mutex::new(Vec::new()),
            Mutex::new(
                [
                    Ok(Confirmed::Applied(applied.clone())),
                    Ok(Confirmed::Replayed(replayed.clone())),
                    last,
                ]
                .into_iter(),
            ),
        );
        let result = run_standalone_execution(
            admitted.clone(),
            Box::pin(future::pending::<Result<Outcome, &str>>()),
            &recorder,
            |(reads, replies), current| {
                Box::pin(async move {
                    reads.lock().unwrap().push((Instant::now(), current.clone()));
                    replies
                        .lock()
                        .unwrap()
                        .next()
                        .expect("the last read ends dispatch")
                })
            },
        )
        .await;
        assert_eq!(result, expected);

        let mut second = admitted.clone();
        second.lease = applied.clone();
        let mut third = admitted.clone();
        third.lease = replayed.clone();
        assert_eq!(
            recorder.0.into_inner().unwrap(),
            [
                (start + Duration::from_secs(2), admitted.clone()),
                (start + Duration::from_secs(4), second),
                (start + Duration::from_secs(6), third),
            ],
        );
    }
}

#[tokio::test]
async fn sealed_retirement_runs_only_the_current_page_with_its_policy() {
    use cma_sandbox_ops::retirement_rules::RetirementPublication;
    use cma_sandbox_ops::worker::scoped_scheduling::drain_sealed_retirements;
    use std::{cell::RefCell, future::ready};

    for (rows, policy, result, expected) in [
        (vec![], Err("policy unavailable"), Ok(0), vec![]),
        (
            vec![17],
            Err("policy unavailable"),
            Err("policy unavailable"),
            vec![0],
        ),
        (vec![17, 23, 31, 41], Ok(19), Ok(1), vec![0, 17, 23, 31, 41]),
        (
            vec![17, 53, 31, 61],
            Ok(19),
            Err("first row"),
            vec![0, 17, 53, 31, 61],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = drain_sealed_retirements(
            rows,
            async {
                calls.borrow_mut().push(0);
                policy
            },
            |row, retained| {
                calls.borrow_mut().push(row);
                assert_eq!(retained, 19);
                ready(match row {
                    17 => Ok(None),
                    23 => Ok(Some(RetirementPublication::Pending)),
                    31 => Ok(Some(RetirementPublication::Retired {
                        purge_after: "2027-01-02T03:04:05Z".into(),
                    })),
                    41 => Ok(Some(RetirementPublication::StaleFence)),
                    53 => Err("first row"),
                    61 => Err("later row"),
                    _ => panic!("unexpected retirement row"),
                })
            },
        )
        .await;
        assert_eq!(actual, result);
        assert_eq!(calls.into_inner(), expected);
    }
}

#[tokio::test]
async fn scoped_maintenance_keeps_the_first_error_and_effect_order() {
    use cma_sandbox_ops::worker::scoped_scheduling::finish_scoped_sweep;
    use std::cell::RefCell;

    async fn record(
        calls: &RefCell<Vec<&'static str>>,
        phase: &'static str,
        outcome: Result<usize, &'static str>,
    ) -> Result<usize, &'static str> {
        calls.borrow_mut().push(phase);
        outcome
    }

    for (first, retired, purged, credentials, expected) in [
        (None, Ok(3), Ok(5), Ok(7), Ok(17)),
        (
            Some("discovery error"),
            Err("retire error"),
            Ok(5),
            Err("credentials error"),
            Err("discovery error"),
        ),
        (
            None,
            Err("retire error"),
            Err("purge error"),
            Ok(7),
            Err("retire error"),
        ),
        (
            None,
            Ok(3),
            Err("purge error"),
            Err("credentials error"),
            Err("purge error"),
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let result = finish_scoped_sweep(
            2,
            first,
            record(&calls, "retire", retired),
            record(&calls, "purge", purged),
            record(&calls, "credentials", credentials),
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(calls.into_inner(), ["retire", "purge", "credentials"]);
    }
}

#[tokio::test]
async fn scoped_sweep_follows_placement_and_page_stop_order() {
    use cma_sandbox_domain::placement::{DuePage, ScopedCandidate, ScopedCursor};
    use cma_sandbox_ops::worker::scoped_scheduling::{drive_scoped_sweep, ScopedSweepResult};
    use std::{cell::RefCell, collections::VecDeque, future::ready};

    let full = Ok(Some(true));
    let last = Ok(Some(false));
    for (pages, results, expected, order) in [
        (
            &[full, full, full, full][..],
            &[Some(Ok(true)); 4][..],
            (false, Ok(4)),
            &["read", "run", "read", "run", "read", "run", "read", "run"][..],
        ),
        (
            &[last][..],
            &[Some(Ok(true))][..],
            (false, Ok(1)),
            &["read", "run"][..],
        ),
        (
            &[full, Err("second read")][..],
            &[Some(Err("first row"))][..],
            (false, Err("first row")),
            &["read", "run", "read"][..],
        ),
        (
            &[full, full][..],
            &[Some(Ok(true)), None][..],
            (true, Ok(1)),
            &["read", "run", "read", "run"][..],
        ),
        (
            &[full, full][..],
            &[Some(Err("first row")), None][..],
            (true, Err("first row")),
            &["read", "run", "read", "run"][..],
        ),
        (&[Ok(None)][..], &[][..], (false, Ok(0)), &["read"][..]),
    ] {
        let pages = RefCell::new(VecDeque::from(pages.to_vec()));
        let results = RefCell::new(VecDeque::from(results.to_vec()));
        let calls = RefCell::new(Vec::new());
        let parent = SandboxId("sbx_scope".into());
        let outcome = drive_scoped_sweep(
            || {
                calls.borrow_mut().push("read");
                ready(pages.borrow_mut().pop_front().unwrap().map(|page| {
                    page.map(|has_next| DuePage {
                        candidates: vec![ScopedCandidate {
                            id: 17,
                            sandbox_id: parent.clone(),
                            shard_id: 7,
                            placement_revision: 5,
                        }],
                        next: has_next.then_some(ScopedCursor {
                            placement_revision: 5,
                            after: 17,
                        }),
                    })
                }))
            },
            |candidate| {
                calls.borrow_mut().push("run");
                assert_eq!(candidate.id, 17);
                ready(results.borrow_mut().pop_front().unwrap())
            },
        )
        .await;
        let actual = match outcome {
            ScopedSweepResult::Interrupted(result) => (true, result),
            ScopedSweepResult::Finished {
                completed,
                first_error,
            } => (false, first_error.map_or(Ok(completed), Err)),
        };
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn sweep_entry_observes_scope_time_and_handlers_in_order() {
    use cma_sandbox_ops::worker::scoped_scheduling::prepare_sweep_entry;
    use std::cell::RefCell;

    let observed = &["time", "handlers"][..];
    let last = i64::MAX as u128;
    for (scope, millis, handlers, expected, order) in [
        (None, None, (false, false, false), Ok(None), &[][..]),
        (
            Some(17),
            None,
            (false, false, false),
            Err("invalid time"),
            &["time"][..],
        ),
        (
            Some(17),
            Some(last + 1),
            (true, false, false),
            Err("invalid time"),
            &["time"][..],
        ),
        (
            Some(17),
            Some(0),
            (false, false, false),
            Err("unregistered"),
            observed,
        ),
        (
            Some(17),
            Some(0),
            (true, false, false),
            Ok(Some((17, 0))),
            observed,
        ),
        (
            Some(18),
            Some(last),
            (false, true, false),
            Ok(Some((18, i64::MAX))),
            observed,
        ),
        (
            Some(19),
            Some(4),
            (false, false, true),
            Ok(Some((19, 4))),
            observed,
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = prepare_sweep_entry(
            scope,
            || {
                calls.borrow_mut().push("time");
                millis
            },
            || {
                calls.borrow_mut().push("handlers");
                handlers
            },
            "invalid time",
            "unregistered",
        );
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn scoped_claim_checks_identity_before_placement_and_pin() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::{
        receiver_acquisition_rules::ScopedClaimAction::{Corrupt, Execute, Release, Skip},
        scoped_scheduling::observe_scoped_claim,
    };
    use std::cell::Cell;

    let executing = context(lease(Some(6), 600), 2);
    let mut fenced = executing.clone();
    fenced.lease.phase = OpExecPhase::FencingRollback;
    for (claim, sandbox, member, pin, placed, expected, sampled) in [
        (&executing, "foreign", "member-one", None, true, Corrupt, 0),
        (
            &executing,
            "sbx_authority",
            "member-two",
            None,
            true,
            Corrupt,
            0,
        ),
        (
            &executing,
            "sbx_authority",
            "member-one",
            Some("foreign"),
            false,
            Release,
            1,
        ),
        (
            &executing,
            "sbx_authority",
            "member-one",
            None,
            true,
            Execute,
            1,
        ),
        (
            &executing,
            "sbx_authority",
            "member-one",
            Some("revive:fixture"),
            true,
            Skip,
            1,
        ),
        (
            &fenced,
            "sbx_authority",
            "member-one",
            Some("foreign"),
            true,
            Skip,
            1,
        ),
        (
            &fenced,
            "sbx_authority",
            "member-one",
            Some("revive:fixture"),
            true,
            Execute,
            1,
        ),
    ] {
        let reads = Cell::new(0);
        let action = observe_scoped_claim(claim, sandbox, member, pin, || {
            reads.set(reads.get() + 1);
            placed
        });
        assert_eq!(action, expected);
        assert_eq!(reads.get(), sampled);
    }
}

#[test]
fn scoped_rollback_uses_the_persisted_operation_and_phase() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::receiver_acquisition_rules::scoped_rollback_matches_lease;

    let mut admitted = lease(Some(19), 900);
    admitted.op_id = "rollback-target".into();
    admitted.phase = OpExecPhase::Executing;
    assert!(scoped_rollback_matches_lease(None, &admitted));
    assert!(!scoped_rollback_matches_lease(
        Some("rollback-target"),
        &admitted
    ));
    admitted.phase = OpExecPhase::FencingRollback;
    assert!(scoped_rollback_matches_lease(None, &admitted));
    assert!(scoped_rollback_matches_lease(
        Some("rollback-target"),
        &admitted
    ));
    assert!(!scoped_rollback_matches_lease(
        Some("prior-operation"),
        &admitted
    ));
    assert!(!scoped_rollback_matches_lease(
        Some("rollback-target "),
        &admitted
    ));
}

#[tokio::test(start_paused = true)]
async fn due_page_keeps_the_cursor_until_matching_readback() {
    use cma_sandbox_domain::placement::{DuePage, ScopedCursor, WorkScope};
    use cma_sandbox_ops::worker::scoped_scheduling::read_scoped_due_page;
    use std::{cell::RefCell, future::ready};

    let cursor = |revision, after| ScopedCursor {
        placement_revision: revision,
        after,
    };
    let cases = [
        (
            None,
            7,
            Some(7),
            Ok(Some((7, "next"))),
            None,
            Some((7, "old")),
            &[][..],
        ),
        (
            Some(6),
            7,
            Some(7),
            Ok(Some((7, "next"))),
            None,
            Some((7, "old")),
            &[][..],
        ),
        (
            Some(7),
            7,
            Some(8),
            Ok(Some((7, "next"))),
            Some("old"),
            Some((7, "old")),
            &["read", "fresh"][..],
        ),
        (
            Some(7),
            7,
            None,
            Ok(Some((7, "next"))),
            Some("old"),
            Some((7, "old")),
            &["read", "fresh"][..],
        ),
        (
            Some(7),
            7,
            Some(7),
            Err("Store unavailable"),
            Some("old"),
            Some((7, "old")),
            &["read"][..],
        ),
        (
            Some(7),
            6,
            Some(7),
            Ok(Some((7, "next"))),
            None,
            Some((7, "next")),
            &["read", "fresh"][..],
        ),
        (
            Some(7),
            7,
            Some(7),
            Ok(None),
            Some("old"),
            None,
            &["read", "fresh"][..],
        ),
    ];
    for (revision, stored, fresh, page, supplied, expected_cursor, order) in cases {
        let mut saved = Some(cursor(stored, "old"));
        let calls = RefCell::new(Vec::new());
        let scope = revision.map(|placement_revision| WorkScope {
            member_instance_id: "member-one",
            protocol: 1,
            buckets: &[11],
            placement_revision,
        });
        let result = read_scoped_due_page(
            scope.as_ref(),
            7,
            &mut saved,
            |scope, after| {
                calls.borrow_mut().push("read");
                assert_eq!(scope.placement_revision, 7);
                assert_eq!(after.map(|cursor| cursor.after), supplied);
                ready(page.map(|next| DuePage::<SandboxId, _> {
                    candidates: Vec::new(),
                    next: next.map(|(revision, after)| cursor(revision, after)),
                }))
            },
            || {
                calls.borrow_mut().push("fresh");
                fresh
            },
        )
        .await;
        let accepted = result.map(|page| page.is_some());
        assert_eq!(
            accepted,
            if revision == Some(7) {
                page.map(|_| fresh == Some(7))
            } else {
                Ok(false)
            }
        );
        assert_eq!(
            saved.map(|cursor| (cursor.placement_revision, cursor.after)),
            expected_cursor
        );
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn scoped_execution_releases_only_lost_or_failed_claims() {
    use cma_operation_runner::fenced_timeout::Outcome;
    use cma_sandbox_ops::worker::scoped_scheduling::settle_scoped_execution;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::sleep;

    for (outcome, expected, order) in [
        (Ok(Outcome::Published), Ok(true), &["execute"][..]),
        (Ok(Outcome::RolledBack), Ok(true), &["execute"][..]),
        (Ok(Outcome::RetryScheduled), Ok(true), &["execute"][..]),
        (Ok(Outcome::AwaitingQuiescence), Ok(true), &["execute"][..]),
        (
            Ok(Outcome::StaleFence),
            Ok(false),
            &["execute", "release", "released"][..],
        ),
        (
            Ok(Outcome::Superseded),
            Ok(false),
            &["execute", "release", "released"][..],
        ),
        (
            Err("Store unavailable"),
            Err("Store unavailable"),
            &["execute", "release", "released"][..],
        ),
    ] {
        let actions = RefCell::new(Vec::new());
        let actual = settle_scoped_execution(
            async {
                actions.borrow_mut().push("execute");
                outcome
            },
            async {
                actions.borrow_mut().push("release");
                sleep(Duration::from_millis(2)).await;
                actions.borrow_mut().push("released");
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(actions.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_entry_confirms_the_exact_selected_dispatch() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::{
        receiver_acquisition_rules::{ObservedProviderEntry, ReceiverDispatchSource},
        receiver_claim::{confirm_receiver_entry, ReceiverChallengeResult},
    };
    use std::{cell::RefCell, future::ready, time::Duration};
    use tokio::time::Instant;

    let original = context(lease(None, 600), 2);
    let mut renewed = original.clone();
    renewed.lease.lease_until_ms = 900;
    let now = Instant::now();
    let deadline = now + Duration::from_millis(25);
    let old_clock = Some((100, now));
    let new_clock = Some((110, now + Duration::from_millis(3)));
    let cases = [
        (
            ObservedProviderEntry::Refuse,
            Ok(None),
            Confirmed::Applied(()),
            false,
            Ok(None),
            &[][..],
        ),
        (
            ObservedProviderEntry::Enter {
                deadline,
                stopped: Some(17),
            },
            Ok(None),
            Confirmed::Replayed(()),
            false,
            Ok(Some((Some(17), None))),
            &["confirm", "placement"][..],
        ),
        (
            ObservedProviderEntry::ChallengeReceiver,
            Ok(Some(31)),
            Confirmed::Applied(()),
            true,
            Ok(Some((None, Some(31)))),
            &["challenge", "confirm", "placement"][..],
        ),
        (
            ObservedProviderEntry::ChallengeReceiver,
            Ok(Some(31)),
            Confirmed::StaleFence,
            true,
            Ok(None),
            &["challenge", "confirm"][..],
        ),
        (
            ObservedProviderEntry::ChallengeReceiver,
            Ok(None),
            Confirmed::Applied(()),
            true,
            Ok(None),
            &["challenge"][..],
        ),
        (
            ObservedProviderEntry::ChallengeReceiver,
            Err("challenge unavailable"),
            Confirmed::Applied(()),
            true,
            Err("challenge unavailable"),
            &["challenge"][..],
        ),
    ];
    for (entry, offered, committed, changed, expected, order) in cases {
        let mut claim = original.clone();
        let mut clock = old_clock;
        let calls = RefCell::new(Vec::new());
        let qualified = if changed { &renewed } else { &original };
        let actual = confirm_receiver_entry(
            &mut claim,
            &mut clock,
            entry,
            |claim, sampled| {
                calls.borrow_mut().push("challenge");
                assert_eq!(claim, original);
                assert_eq!(sampled, old_clock);
                ready(ReceiverChallengeResult {
                    claim: renewed.clone(),
                    clock: new_clock,
                    result: offered.map(|receiver| {
                        receiver.map(|value| ReceiverDispatchSource::Bound {
                            deadline,
                            receiver: value,
                        })
                    }),
                })
            },
            |observed| {
                calls.borrow_mut().push("confirm");
                assert_eq!(&observed, qualified);
                ready(Ok(committed))
            },
            || {
                calls.borrow_mut().push("placement");
                true
            },
        )
        .await;
        let actual = actual.map(|dispatch| {
            dispatch.map(|dispatch| {
                assert_eq!(dispatch.deadline, deadline);
                (dispatch.stopped, dispatch.receiver)
            })
        });
        assert_eq!(actual, expected);
        assert_eq!(&claim, qualified);
        assert_eq!(clock, if changed { new_clock } else { old_clock });
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn acquisition_keeps_the_selected_phase_and_final_claim() {
    use cma_sandbox_ops::worker::receiver_claim::{
        drive_receiver_acquisition, AcquiredWorkerLease,
    };
    use std::{cell::RefCell, future::ready};
    use tokio::time::Instant;

    let original = context(lease(None, 600), 2);
    let mut acquired = original.clone();
    acquired.owner_epoch = 3;
    let mut qualified = acquired.clone();
    qualified.lease.lease_until_ms = 900;
    let clock = (47, Instant::now());
    let cases = [
        (Ok(false), Ok(true), Ok(Some(17)), Ok(None), &["read"][..]),
        (
            Err("read failed"),
            Ok(true),
            Ok(Some(17)),
            Err("read failed"),
            &["read"][..],
        ),
        (
            Ok(true),
            Ok(false),
            Ok(Some(17)),
            Ok(None),
            &["read", "acquire"][..],
        ),
        (
            Ok(true),
            Err("write failed"),
            Ok(Some(17)),
            Err("write failed"),
            &["read", "acquire"][..],
        ),
        (
            Ok(true),
            Ok(true),
            Ok(Some(17)),
            Ok(Some(17)),
            &["read", "acquire", "qualify"][..],
        ),
        (
            Ok(true),
            Ok(true),
            Ok(None),
            Ok(None),
            &["read", "acquire", "qualify", "displace"][..],
        ),
        (
            Ok(true),
            Ok(true),
            Err("provider"),
            Err("provider"),
            &["read", "acquire", "qualify", "displace"][..],
        ),
    ];
    for (read, write, result, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let actual = drive_receiver_acquisition(
            async {
                calls.borrow_mut().push("read");
                read.map(|present| present.then(|| (original.clone(), clock)))
            },
            |claim, sample| {
                calls.borrow_mut().push("acquire");
                assert_eq!(claim, original);
                assert_eq!(sample, clock);
                ready(write.map(|held| {
                    held.then(|| AcquiredWorkerLease {
                        claim: acquired.clone(),
                        clock: None,
                        phase: "reviving",
                    })
                }))
            },
            |lease: AcquiredWorkerLease<&str>| {
                calls.borrow_mut().push("qualify");
                assert_eq!(lease.claim, acquired);
                assert_eq!(lease.clock, None);
                assert_eq!(lease.phase, "reviving");
                ready((qualified.clone(), result))
            },
            |claim| {
                calls.borrow_mut().push("displace");
                assert_eq!(claim, qualified);
                ready(())
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn grant_deadline_reads_the_exact_placed_snapshot() {
    use cma_sandbox_domain::placement::{ScopedCandidate, WorkScope};
    use cma_sandbox_ops::worker::receiver_placement_observation::observe_receiver_grant_placement;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::Instant;

    let sandbox = SandboxId("sbx_grant_deadline".into());
    let shard = layer2_core::sandbox_shard_id(sandbox.as_str());
    let buckets = [shard];
    let scope = WorkScope {
        member_instance_id: "member-one",
        protocol: 1,
        buckets: &buckets,
        placement_revision: 5,
    };
    let candidate = ScopedCandidate {
        id: sandbox.clone(),
        sandbox_id: sandbox,
        shard_id: shard,
        placement_revision: 5,
    };
    let sampled_at = Instant::now() - Duration::from_millis(2);
    let until = sampled_at + Duration::from_millis(11);
    for (snapshot, expected, order) in [
        (None, None, &["snapshot"][..]),
        (Some(None), None, &["snapshot", "scope"][..]),
        (Some(Some(4)), None, &["snapshot", "scope"][..]),
        (
            Some(Some(5)),
            Some(until),
            &["snapshot", "scope", "deadline"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let actual = observe_receiver_grant_placement(
            sampled_at,
            |at| {
                assert_eq!(at, sampled_at);
                calls.borrow_mut().push("snapshot");
                snapshot.map(|revision| (revision, until, buckets))
            },
            |view| {
                calls.borrow_mut().push("scope");
                view.0.map(|placement_revision| WorkScope {
                    member_instance_id: "member-one",
                    protocol: 1,
                    buckets: &view.2,
                    placement_revision,
                })
            },
            |view| {
                calls.borrow_mut().push("deadline");
                view.1
            },
            &scope,
            &candidate,
        );
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn displaced_receiver_releases_the_original_claim_before_waking() {
    use cma_sandbox_domain::{placement::WorkScope, status::SandboxStatus};
    use cma_sandbox_ops::worker::receiver_acquisition::handle_displaced_receiver;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{sleep, Instant};

    let claim = context(lease(Some(6), 700), 2);
    for (placed, member, order) in [
        (true, "member-two", &["original"][..]),
        (false, "member-one", &["original", "snapshot", "wake"][..]),
        (
            false,
            "member-two",
            &["original", "snapshot", "release", "released", "wake"][..],
        ),
    ] {
        let events = RefCell::new(Vec::new());
        let before = Instant::now();
        handle_displaced_receiver(
            &claim,
            11,
            || {
                events.borrow_mut().push("original");
                placed
            },
            |at| {
                assert_eq!(at, before);
                events.borrow_mut().push("snapshot");
                Some(member)
            },
            |member| {
                Some(WorkScope {
                    member_instance_id: member,
                    protocol: 1,
                    buckets: &[11],
                    placement_revision: 3,
                })
            },
            |status, observed| {
                let events = &events;
                let claim = &claim;
                async move {
                    assert_eq!(status, SandboxStatus::Reviving);
                    assert_eq!(observed, claim);
                    events.borrow_mut().push("release");
                    sleep(Duration::from_millis(1)).await;
                    events.borrow_mut().push("released");
                }
            },
            || events.borrow_mut().push("wake"),
        )
        .await;
        assert_eq!(events.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_qualification_finishes_displacement_before_returning() {
    use cma_sandbox_ops::worker::receiver_acquisition::finish_receiver_qualification;
    use std::{cell::Cell, time::Duration};
    use tokio::time::{sleep, Instant};

    let claim = context(lease(Some(6), 100), 3);
    for (qualified, displaced) in [
        (Ok(Some(claim.clone())), false),
        (Ok(None), true),
        (Err("Store unavailable"), true),
    ] {
        let selected = Cell::new(false);
        let started = Instant::now();
        let result = finish_receiver_qualification(qualified.clone(), async {
            sleep(Duration::from_millis(11)).await;
            selected.set(true);
        })
        .await;
        assert_eq!(result, qualified);
        assert_eq!(selected.get(), displaced);
        assert_eq!(
            started.elapsed(),
            Duration::from_millis(if displaced { 11 } else { 0 })
        );
    }
}

#[tokio::test(start_paused = true)]
async fn worker_lease_plans_from_the_admitted_claim_and_clock() {
    use cma_operation_runner::receiver::WorkerReclaim;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::{acquire_observed_worker_lease, WorkerLeasePorts},
        receiver_acquisition_rules::OperationGrantRenewal,
    };
    use std::{cell::RefCell, future::ready};
    use tokio::time::Instant;

    let sample = (100, Instant::now());
    let cases = [
        (
            2_100,
            7,
            "member-one",
            true,
            Some((7, true)),
            &["placement"][..],
        ),
        (
            2_099,
            7,
            "member-one",
            true,
            Some((7, false)),
            &["placement", "renew"][..],
        ),
        (
            2_100,
            7,
            "member-one",
            false,
            None,
            &["placement", "release"][..],
        ),
        (2_100, 7, "member-two", false, None, &["placement"][..]),
        (
            100,
            7,
            "member-two",
            true,
            Some((8, false)),
            &["placement", "reclaim"][..],
        ),
        (100, u64::MAX, "member-two", true, None, &["placement"][..]),
    ];
    for (expiry, epoch, member, placed, expected, order) in cases {
        let original = context(lease(None, expiry), epoch);
        let calls = RefCell::new(Vec::new());
        let result = acquire_observed_worker_lease(
            original.clone(),
            sample,
            member,
            || {
                calls.borrow_mut().push("placement");
                placed
            },
            WorkerLeasePorts {
                release: |claim: OperationContext| {
                    assert_eq!(claim, original);
                    calls.borrow_mut().push("release");
                    ready(())
                },
                reclaim: |mut claim: OperationContext, next_epoch, source| {
                    assert_eq!(claim, original);
                    assert_eq!(next_epoch, 8);
                    assert!(matches!(source, WorkerReclaim::Expired));
                    calls.borrow_mut().push("reclaim");
                    claim.owner_epoch = 8;
                    ready(Ok(Some(claim)))
                },
                renew: |claim: OperationContext| {
                    assert_eq!(claim, original);
                    calls.borrow_mut().push("renew");
                    ready(Ok(OperationGrantRenewal::AtDeadline))
                },
            },
            "owner epoch exhausted",
        )
        .await;
        if epoch == u64::MAX {
            assert!(matches!(result, Err("owner epoch exhausted")));
        } else {
            match (result.unwrap(), expected) {
                (Some((claim, clock)), Some((owner_epoch, keep_sample))) => {
                    let mut expected_claim = original;
                    expected_claim.owner_epoch = owner_epoch;
                    assert_eq!(claim, expected_claim);
                    assert_eq!(clock, keep_sample.then_some(sample));
                }
                (None, None) => {}
                other => panic!("unexpected lease result: {other:?}"),
            }
        }
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn provider_placement_checks_custody_before_the_router() {
    use cma_operation_runner::receiver::ReceiverResource;
    use cma_sandbox_ops::worker::receiver_acquisition::observe_pinned_provider_placement;
    use std::cell::Cell;

    let pinned = context(lease(None, 100), 2);
    let claim = pinned.receiver_claim();
    for expiry in [99, 100, 101] {
        let requested = context(lease(None, expiry), 2);
        for placed in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                observe_pinned_provider_placement(claim, requested.receiver_claim(), || {
                    reads.set(reads.get() + 1);
                    placed
                }),
                placed,
            );
            assert_eq!(reads.get(), 1);
        }
    }

    let foreign_lease = context(lease(Some(6), 100), 2);
    for requested in [
        ReceiverClaim { epoch: 1, ..claim },
        ReceiverClaim { epoch: 3, ..claim },
        ReceiverClaim {
            sandbox: "sbx_other",
            ..claim
        },
        ReceiverClaim {
            generation: 2,
            ..claim
        },
        ReceiverClaim {
            attempt: 3,
            ..claim
        },
        ReceiverClaim {
            resource: ReceiverResource::Workspace("workspace"),
            ..claim
        },
        ReceiverClaim {
            target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: "runtime-old",
                boot: "boot-one",
                home: "home-other",
            }),
            ..claim
        },
        foreign_lease.receiver_claim(),
    ] {
        assert!(!observe_pinned_provider_placement(claim, requested, || {
            panic!("foreign custody sampled placement")
        }));
    }
}

#[test]
fn receiver_send_reads_placement_before_the_lease_clock() {
    use cma_sandbox_ops::worker::receiver_acquisition::observe_confirmed_receiver_send;
    use std::cell::RefCell;

    for (requested, placed, remaining, accepted, events) in [
        ("other", true, 1, false, &[][..]),
        ("pinned", false, 1, false, &["placement"][..]),
        ("pinned", true, 0, false, &["placement", "clock"][..]),
        ("pinned", true, 1, true, &["placement", "clock"][..]),
    ] {
        let observed = RefCell::new(Vec::new());
        assert_eq!(
            observe_confirmed_receiver_send(
                "pinned",
                requested,
                || {
                    observed.borrow_mut().push("placement");
                    placed
                },
                || {
                    observed.borrow_mut().push("clock");
                    remaining
                },
            ),
            accepted,
        );
        assert_eq!(observed.into_inner(), events);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_dispatch_retains_evidence_after_final_confirmation() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::confirm_receiver_dispatch,
        receiver_acquisition_rules::{ReceiverDispatch, ReceiverDispatchSource},
    };
    use std::{cell::RefCell, time::Duration};
    use tokio::time::Instant;

    let claim = context(lease(None, 100), 2);
    let deadline = Instant::now() + Duration::from_secs(1);
    for (confirmation, placed, events, accepted) in [
        (
            Ok(Confirmed::Applied(())),
            true,
            &["store", "placement"][..],
            true,
        ),
        (
            Ok(Confirmed::Replayed(())),
            false,
            &["store", "placement"][..],
            false,
        ),
        (Ok(Confirmed::StaleFence), true, &["store"][..], false),
        (Err("Store unavailable"), true, &["store"][..], false),
    ] {
        let recorded = RefCell::new(Vec::new());
        let result = confirm_receiver_dispatch::<_, (), _>(
            &claim,
            ReceiverDispatchSource::Provider {
                deadline,
                stopped: Some("original"),
            },
            async {
                recorded.borrow_mut().push("store");
                confirmation
            },
            || {
                recorded.borrow_mut().push("placement");
                placed
            },
        )
        .await;
        assert_eq!(recorded.into_inner(), events);
        assert_eq!(
            result,
            confirmation.map(|_| accepted.then_some(ReceiverDispatch {
                deadline,
                stopped: Some("original"),
                witness: None,
                receiver: None,
            }))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_acquisition_reads_only_the_pinned_candidate() {
    use cma_sandbox_domain::{
        lease::MajorOpKind,
        placement::{ScopedCandidate, WorkScope},
    };
    use cma_sandbox_ops::worker::receiver_acquisition::read_receiver_acquisition;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{advance, Instant};

    let claim = context(lease(None, 100), 2);
    let shard = layer2_core::sandbox_shard_id(claim.sandbox_id.as_str());
    let buckets = [shard];
    let scope = WorkScope {
        member_instance_id: "member-one",
        protocol: 1,
        buckets: &buckets,
        placement_revision: 7,
    };
    let mut candidate = ScopedCandidate {
        id: claim.sandbox_id.clone(),
        sandbox_id: claim.sandbox_id.clone(),
        shard_id: shard,
        placement_revision: 6,
    };
    let refused = read_receiver_acquisition::<&str>(
        &scope,
        &candidate,
        None,
        async { panic!("a stale placement polled the Store read") },
        |_| panic!("a stale placement queried provider capability"),
    )
    .await;
    assert_eq!(refused, Ok(None));
    candidate.placement_revision = 7;

    for (unavailable, expected) in [
        (Ok(None), Ok(None)),
        (Err("read unavailable"), Err("read unavailable")),
    ] {
        assert_eq!(
            read_receiver_acquisition(
                &scope,
                &candidate,
                None,
                std::future::ready(unavailable),
                |_| panic!("an absent claim queried provider capability"),
            )
            .await,
            expected,
        );
    }

    let other = read_receiver_acquisition(
        &scope,
        &candidate,
        Some("other-operation"),
        std::future::ready(Ok::<_, &str>(Some((claim.clone(), 417)))),
        |_| panic!("a foreign operation queried provider capability"),
    )
    .await;
    assert_eq!(other, Ok(None));

    let before = Instant::now();
    let calls = RefCell::new(Vec::new());
    let admitted = read_receiver_acquisition(
        &scope,
        &candidate,
        Some("revive:fixture"),
        async {
            advance(Duration::from_nanos(3)).await;
            calls.borrow_mut().push("store");
            Ok::<_, &str>(Some((claim.clone(), 417)))
        },
        |kind| {
            assert_eq!(kind, MajorOpKind::ReviveSandbox);
            calls.borrow_mut().push("provider");
            true
        },
    )
    .await;
    assert_eq!(admitted, Ok(Some((claim, (417, before)))));
    assert_eq!(calls.into_inner(), ["store", "provider"]);
    assert_eq!(
        Instant::now().duration_since(before),
        Duration::from_nanos(3)
    );
}

#[tokio::test(start_paused = true)]
async fn placed_dispatch_checks_expiry_before_witness_and_effect() {
    use cma_sandbox_ops::worker::receiver_acquisition::run_receiver_dispatch;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{advance, Instant};

    let deadline = Instant::now() + Duration::from_nanos(1);
    let delayed = run_receiver_dispatch(
        deadline,
        Some("custody_confirmed"),
        |_| panic!("an expired dispatch emitted its witness"),
        async { panic!("an expired dispatch polled its effect") },
    );
    advance(Duration::from_nanos(1)).await;
    assert_eq!(delayed.await, None::<()>);

    for (witness, expected) in [
        (
            Some("custody_confirmed"),
            &["custody_confirmed", "effect"][..],
        ),
        (None, &["effect"][..]),
    ] {
        let events = RefCell::new(Vec::new());
        let result = run_receiver_dispatch(
            Instant::now() + Duration::from_nanos(1),
            witness,
            |event| events.borrow_mut().push(event),
            async {
                events.borrow_mut().push("effect");
                17
            },
        )
        .await;
        assert_eq!(result, Some(17));
        assert_eq!(events.into_inner(), expected);
    }
}

#[tokio::test]
async fn receiver_confirmation_reads_binding_only_after_an_epoch_change() {
    use cma_sandbox_ops::worker::receiver_acquisition::observe_receiver_binding;
    use std::cell::Cell;

    assert_eq!(
        observe_receiver_binding::<&str>(7, 7, async {
            panic!("the original owner epoch polled a binding read")
        })
        .await,
        Ok(true),
    );
    for committed in [6, 8] {
        for binding in [Ok(true), Ok(false), Err("Store unavailable")] {
            let reads = Cell::new(0);
            assert_eq!(
                observe_receiver_binding(7, committed, async {
                    reads.set(reads.get() + 1);
                    binding
                })
                .await,
                binding,
            );
            assert_eq!(reads.get(), 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn refreshed_grant_readback_keeps_custody_and_clock_order() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::receiver_acquisition::read_refreshed_grant;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{advance, Instant};

    let expected = context(lease(None, 100), 2);
    let renewed = context(lease(None, 101), 2);
    let mut foreign_boot = renewed.clone();
    foreign_boot.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-old".into(),
        boot_id: "boot-other".into(),
        home_identity: "home-one".into(),
    };
    let cases = [
        (Ok(None), Ok(Confirmed::Replayed(())), Ok(false), false),
        (
            Ok(Some((context(lease(None, 101), 3), 52, Some(())))),
            Ok(Confirmed::Applied(())),
            Ok(false),
            false,
        ),
        (
            Ok(Some((context(lease(Some(7), 101), 2), 53, None))),
            Ok(Confirmed::Applied(())),
            Ok(false),
            false,
        ),
        (
            Ok(Some((context(lease(None, 99), 2), 54, Some(())))),
            Ok(Confirmed::Applied(())),
            Ok(false),
            false,
        ),
        (
            Ok(Some((foreign_boot, 55, Some(())))),
            Ok(Confirmed::Applied(())),
            Ok(false),
            false,
        ),
        (
            Ok(Some((renewed.clone(), 56, None))),
            Ok(Confirmed::StaleFence),
            Ok(false),
            true,
        ),
        (
            Ok(Some((renewed.clone(), 57, None))),
            Err("confirm unavailable"),
            Err("confirm unavailable"),
            true,
        ),
        (
            Ok(Some((renewed.clone(), 58, Some(())))),
            Ok(Confirmed::Applied(())),
            Ok(true),
            false,
        ),
        (
            Err("read unavailable"),
            Ok(Confirmed::Applied(())),
            Err("read unavailable"),
            false,
        ),
    ];
    for (read, confirmation, result, confirms) in cases {
        let calls = RefCell::new(Vec::new());
        let before_read = Instant::now();
        let actual = read_refreshed_grant(
            &expected,
            async {
                calls.borrow_mut().push("read");
                advance(Duration::from_millis(1)).await;
                read
            },
            async |claim| {
                calls.borrow_mut().push("confirm");
                assert_eq!(claim, renewed);
                confirmation
            },
        )
        .await;
        assert_eq!(
            actual,
            result.map(|adopt| adopt.then(|| (renewed.clone(), 58, before_read)))
        );
        assert_eq!(
            calls.into_inner().as_slice(),
            if confirms {
                &["read", "confirm"][..]
            } else {
                &["read"][..]
            }
        );
    }
}

#[tokio::test]
async fn rollback_reread_keeps_the_original_fence_and_phase() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::receiver_acquisition::reread_receiver_rollback;

    let original = context(lease(None, 100), 2);
    let mut accepted = context(lease(None, 101), 2);
    accepted.lease.phase = OpExecPhase::FencingRollback;
    let mut foreign = accepted.clone();
    foreign.lease.op_fence += 1;
    for (read, outcome) in [
        (Ok(None), Ok(false)),
        (Ok(Some(original.clone())), Ok(false)),
        (Ok(Some(foreign)), Ok(false)),
        (Err("read unavailable"), Err("read unavailable")),
        (Ok(Some(accepted.clone())), Ok(true)),
    ] {
        let mut claim = original.clone();
        assert_eq!(
            reread_receiver_rollback(&mut claim, async { read }).await,
            outcome
        );
        assert_eq!(claim.lease.phase, OpExecPhase::FencingRollback);
        if outcome == Ok(true) {
            assert_eq!(claim, accepted);
        } else {
            let mut fenced_original = original.clone();
            fenced_original.lease.phase = OpExecPhase::FencingRollback;
            assert_eq!(claim, fenced_original);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_challenge_window_keeps_lease_and_clock_observations() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::observe_receiver_grant_window,
        receiver_acquisition_rules::receiver_grant_clock_window,
    };
    use std::time::Duration;
    use tokio::time::{advance, Instant};

    let lease = lease(None, 47);
    let sampled_at = Instant::now();
    let placement = sampled_at + Duration::from_millis(30);
    advance(Duration::from_millis(7)).await;
    let window = observe_receiver_grant_window(&lease, (11, sampled_at), placement);
    assert_eq!(
        (window.phase, window.lease_until_ms, window.deadline_at_ms),
        (OpExecPhase::Executing, 47, 500)
    );
    assert_eq!(
        (window.server_now_ms, window.placement_remaining_ms),
        (18, 23)
    );
    let saturated = receiver_grant_clock_window(&lease, i64::MAX - 2, 9, u128::MAX);
    assert_eq!(
        (saturated.server_now_ms, saturated.placement_remaining_ms),
        (i64::MAX, i64::MAX)
    );
    let negative = receiver_grant_clock_window(&lease, i64::MIN, u128::MAX, 0);
    assert_eq!(
        (negative.server_now_ms, negative.placement_remaining_ms),
        (-1, 0)
    );
    advance(Duration::from_millis(23)).await;
    assert_eq!(
        observe_receiver_grant_window(&lease, (11, sampled_at), placement).placement_remaining_ms,
        0
    );
}

#[test]
fn receiver_watermark_plan_rule() {
    use WatermarkPlan::*;
    assert_eq!(receiver_watermark_plan(true, Some(17)), Skip);
    assert_eq!(receiver_watermark_plan(false, Some(17)), Observed(17));
    assert_eq!(receiver_watermark_plan(false, None::<u64>), Read);
}

#[test]
fn receiver_watermark_failure_rule() {
    assert_eq!(
        receiver_watermark_failure(WatermarkFailure::Unavailable),
        WatermarkDisposition::Continue
    );
    assert_eq!(
        receiver_watermark_failure(WatermarkFailure::Unsupported),
        WatermarkDisposition::Continue
    );
    assert_eq!(
        receiver_watermark_failure(WatermarkFailure::Revoked),
        WatermarkDisposition::Conflict
    );
    assert_eq!(
        receiver_watermark_failure(WatermarkFailure::Other),
        WatermarkDisposition::Corrupt
    );
}

#[test]
fn bound_receiver_current_rule() {
    use cma_operation_runner::receiver::ReceiverResource;

    let original_lease = lease(None, 100);
    let original = ReceiverClaim {
        sandbox: "sbx_authority",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-old",
            boot: "boot-one",
            home: "home-one",
        }),
        lease: &original_lease,
        epoch: 2,
        generation: 1,
        attempt: 2,
    };
    let extended = lease(None, 101);
    let current = ReceiverClaim {
        epoch: 3,
        lease: &extended,
        ..original
    };
    assert!(bound_receiver_current(current, original, 3));
    assert!(!bound_receiver_current(current, original, 2));
    let changed = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-old",
            boot: "boot-other",
            home: "home-one",
        }),
        ..current
    };
    assert!(!bound_receiver_current(changed, original, 3));
    let raw_origin_changed = lease(Some(7), 101);
    assert!(!bound_receiver_current(
        ReceiverClaim {
            lease: &raw_origin_changed,
            ..current
        },
        original,
        3
    ));
    let shortened = lease(None, 99);
    assert!(!bound_receiver_current(
        ReceiverClaim {
            lease: &shortened,
            ..current
        },
        original,
        3
    ));
}

#[test]
fn renewed_revive_lease_rule() {
    let original = lease(None, 100);
    let extended = lease(None, 101);
    assert_eq!(
        renewed_revive_lease(&original, Some(extended.clone()), 100),
        Some(extended.clone())
    );
    assert_eq!(renewed_revive_lease(&original, Some(extended), 101), None);
    assert_eq!(
        renewed_revive_lease(&original, Some(lease(Some(7), 101)), 100),
        None
    );
    assert_eq!(renewed_revive_lease(&original, None, 100), None);
}

#[tokio::test(start_paused = true)]
async fn retained_revive_reads_clock_then_lease_only_when_needed() {
    use std::sync::Mutex;
    use tokio::time::Instant;

    use cma_sandbox_ops::receiver_incarnation::verify_bound_revive_custody;

    let original = lease(None, 100);
    let bound = context(lease(None, 101), 3);
    let calls = Mutex::new(Vec::new());

    for (upper, expected) in [(100, Some(100)), (101, Some(120))] {
        let actual = verify_bound_revive_custody(
            &bound,
            &original,
            upper,
            Instant::now(),
            async {
                calls.lock().unwrap().push("clock");
                Ok(120)
            },
            async {
                calls.lock().unwrap().push("lease");
                Ok(Some(lease(None, 121)))
            },
        )
        .await
        .unwrap();
        assert_eq!(actual.as_ref().map(|value| value.now_ms), expected);
        assert_eq!(
            actual.map(|value| value.lease.lease_until_ms),
            Some(if upper == 100 { 101 } else { 121 })
        );
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            if upper == 100 {
                &[][..]
            } else {
                &["clock", "lease"][..]
            }
        );
    }
    calls.lock().unwrap().clear();
    let stale = verify_bound_revive_custody(
        &bound,
        &lease(Some(7), 100),
        101,
        Instant::now(),
        async { panic!("a foreign lease must not sample the server clock") },
        async { panic!("a foreign lease must not read back custody") },
    )
    .await
    .unwrap();
    assert!(stale.is_none());
}

#[tokio::test]
async fn receiver_bind_keeps_the_watermark_and_readback_order() {
    use std::sync::Mutex;

    use cma_sandbox_ops::receiver_incarnation::bind_verified_receiver;
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer3_adapter::{
        owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark},
        wire::v4::RuntimeIdentity,
        AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
        ConversationUpdate, ResourceReading, Result, RetainedAgentSettings, RuntimeHandle,
        SandboxAdapter, SandboxSpec,
    };

    struct Adapter {
        calls: Mutex<Vec<&'static str>>,
        result: Result<SandboxOwnerWatermark>,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for Adapter {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        async fn read_sandbox_owner_watermark(
            &self,
            handle: &RuntimeHandle,
            receiver: &RuntimeIdentity,
        ) -> Result<SandboxOwnerWatermark> {
            self.calls.lock().unwrap().push("watermark");
            assert_eq!(handle.as_str(), "runtime-old");
            assert_eq!(receiver.sandbox_id, "sbx_authority");
            self.result.clone()
        }

        async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
            panic!("receiver binding does not provision")
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            _: RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> Result<ConversationChannel> {
            panic!("receiver binding does not reconnect")
        }

        async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
            panic!("receiver binding does not query capacity")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
            panic!("receiver binding does not tear down the runtime")
        }
    }

    let (_, mut status) = super::runtime_authority_fixture();
    let handle = RuntimeHandle::new("runtime-old");
    let original = context(lease(None, 100), 2);
    let current = context(lease(None, 101), 3);
    let watermark = SandboxOwnerWatermark {
        receiver: RuntimeIdentity {
            sandbox_id: status.sandbox_id.clone(),
            generation: status.generation,
            home_identity: status.home_identity.clone(),
            boot_id: status.boot_id.clone(),
        },
        record: SandboxOwnerRecord::Absent,
    };

    let errors = all_adapter_errors();
    let successes = [
        (true, true, Ok(watermark.clone()), &["bind", "readback"][..]),
        (
            false,
            true,
            Ok(watermark.clone()),
            &["bind", "readback"][..],
        ),
        (
            false,
            false,
            Ok(watermark.clone()),
            &["watermark", "bind", "readback"][..],
        ),
    ];
    let failures = errors.into_iter().map(|error| {
        let expected = if matches!(
            error,
            AdapterError::Unavailable(_) | AdapterError::Unsupported(_)
        ) {
            &["watermark", "bind", "readback"][..]
        } else {
            &["watermark"][..]
        };
        (false, false, Err(error), expected)
    });
    for (already_bound, embedded, reply, expected) in successes.into_iter().chain(failures) {
        let did_read = !already_bound && !embedded;
        let provider_error = reply.as_ref().err().cloned();
        let expected_watermark =
            (!already_bound && (embedded || reply.is_ok())).then_some(&watermark);
        status.owner_watermark = embedded.then_some(watermark.clone());
        let adapter = Adapter {
            calls: Mutex::new(Vec::new()),
            result: reply,
        };
        let calls = &adapter.calls;
        let read_current = current.clone();
        let written = bind_verified_receiver(
            &adapter,
            &original,
            already_bound,
            &handle,
            &status,
            |receiver, observed| async move {
                calls.lock().unwrap().push("bind");
                assert_eq!(receiver.sandbox_id, "sbx_authority");
                assert_eq!(observed.as_ref(), expected_watermark);
                Ok(3)
            },
            async {
                calls.lock().unwrap().push("readback");
                Ok(Some(read_current))
            },
        )
        .await;
        match provider_error.filter(|_| did_read) {
            Some(AdapterError::AccessRevoked) => {
                assert!(matches!(written, Err(SandboxStoreError::Conflict)));
            }
            None | Some(AdapterError::Unavailable(_) | AdapterError::Unsupported(_)) => {
                assert_eq!(written.unwrap(), current);
            }
            Some(error) => {
                assert_eq!(written, Err(SandboxStoreError::Corrupt(error.to_string())));
            }
        }
        assert_eq!(calls.lock().unwrap().as_slice(), expected);
    }
}

pub(super) fn all_adapter_errors() -> [layer3_adapter::AdapterError; 28] {
    use layer3_adapter::agent_sandbox::{
        RuntimeCapacityFailure, RuntimeCapacityReason, RuntimeWorkloadClass,
    };
    use layer3_adapter::{
        agent_sandbox::NativeClaimGuardReason, wire::v4::InitializeWorkspaceFailureEvidence,
        AgentSkillUpgradeRefusal, RuntimeContractMismatch, RuntimeStartupFailure,
        RuntimeStartupFailureClass, RuntimeTargetStartupExit,
    };
    use layer3_adapter::{AdapterError, RuntimeCapacityKind};

    [
        AdapterError::Unavailable("fixture".into()),
        AdapterError::Rejected("fixture".into()),
        AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
            kind: RuntimeCapacityKind::Request,
            class: RuntimeWorkloadClass::Ordinary,
            reason: RuntimeCapacityReason::Exhausted,
        }),
        AdapterError::PromptNotWritten("prompt".into()),
        AdapterError::InputAuthorityUnavailable("authority".into()),
        AdapterError::DesktopStarting,
        AdapterError::DesktopFailed,
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
        AdapterError::InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence {
            rt_op_id: "a".repeat(64),
            workspace_id: "workspace-1".into(),
            name: "workspace".into(),
            authority_fence: 7,
            reason: "discarded".into(),
        }),
        AdapterError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift,
        AdapterError::NativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift,
        AdapterError::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim,
        AdapterError::NativePoolDrainAttachedMember,
        AdapterError::NativePoolDefinitionAbsent {
            pool: false,
            template: true,
        },
        AdapterError::AccessRevoked,
        AdapterError::StaleFence { current_fence: 7 },
        AdapterError::SkillUpgradeRefused(AgentSkillUpgradeRefusal::Modified),
        AdapterError::OperationIdentityConflict("operation".into()),
        AdapterError::RuntimeLedgerHold("ledger".into()),
        AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
            RuntimeStartupFailureClass::OutOfMemory,
            3,
        )),
        AdapterError::AtCapacity("unrelated capacity".into()),
        AdapterError::TransactionCleanupCapacityExhausted,
        AdapterError::Unsupported("unsupported".into()),
        AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
            image: "fixture".into(),
            expected: "3".into(),
            found: Some("2".into()),
        }),
        AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
            sandbox_uid: "sandbox".into(),
            pod_uid: "pod".into(),
            generation: 1,
            target_image: "fixture".into(),
            container_id: "container".into(),
            exit_code: 2,
            reason: None,
        }),
    ]
}

#[tokio::test(start_paused = true)]
async fn receiver_grant_driver_checks_the_committed_custody() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::{acquire_receiver_grant, ReceiverGrantPorts},
        receiver_acquisition_rules::OperationGrantRenewal,
    };
    use std::{cell::RefCell, collections::VecDeque, future::ready, time::Duration};
    use tokio::time::Instant;

    let start = Instant::now();
    let deadline = |ms| start + Duration::from_millis(ms);
    let cases: &[(&[Option<u64>], i64, bool, bool, bool, &[&str])] = &[
        (&[None], 4_000, false, false, false, &["placement"]),
        (
            &[Some(4_000), Some(4_000)],
            4_000,
            false,
            false,
            true,
            &["placement", "placement", "challenge", "authority"],
        ),
        (
            &[Some(1_900), Some(1_900)],
            1_900,
            false,
            false,
            true,
            &[
                "placement",
                "renew",
                "refresh",
                "placement",
                "clock",
                "challenge",
                "authority",
            ],
        ),
        (
            &[Some(1_900), Some(4_000), Some(4_000)],
            1_900,
            true,
            true,
            true,
            &[
                "placement",
                "renew",
                "refresh",
                "placement",
                "readback",
                "placement",
                "challenge",
                "authority",
            ],
        ),
        (
            &[Some(1_900), Some(4_000)],
            1_900,
            true,
            false,
            false,
            &[
                "placement",
                "renew",
                "refresh",
                "placement",
                "readback",
                "confirm",
            ],
        ),
        (
            &[Some(4_000), Some(1_000)],
            4_000,
            false,
            false,
            false,
            &["placement", "placement"],
        ),
    ];
    for &(placements, expiry, renew, held, authorized, expected_calls) in cases {
        let mut expected = context(lease(None, expiry), 2);
        expected.lease.deadline_at_ms = 5_000;
        let mut renewed = expected.clone();
        renewed.lease.lease_until_ms = 4_000;
        let committed = if renew { &renewed } else { &expected };
        let placements = RefCell::new(VecDeque::from(placements.to_vec()));
        let calls = RefCell::new(Vec::new());
        let mut claim = expected.clone();
        let mut clock = Some((0, start));
        let result = acquire_receiver_grant(
            &mut claim,
            &mut clock,
            ReceiverGrantPorts {
                placement: |at| {
                    assert_eq!(at, start);
                    calls.borrow_mut().push("placement");
                    placements.borrow_mut().pop_front().unwrap().map(deadline)
                },
                server_time: || {
                    calls.borrow_mut().push("clock");
                    ready(Ok::<_, &str>(51))
                },
                renew: |claim| {
                    calls.borrow_mut().push("renew");
                    assert_eq!(claim, expected);
                    ready(Ok(if renew {
                        OperationGrantRenewal::Renewed(renewed.clone())
                    } else {
                        OperationGrantRenewal::AtDeadline
                    }))
                },
                refresh: |min| {
                    calls.borrow_mut().push("refresh");
                    assert_eq!(min, Duration::from_millis(2_000));
                    ready(renew)
                },
                readback: |claim| {
                    calls.borrow_mut().push("readback");
                    assert_eq!(claim, renewed);
                    ready(Ok(Some((claim, 417, held.then_some(())))))
                },
                confirm: |claim| {
                    calls.borrow_mut().push("confirm");
                    assert_eq!(claim, renewed);
                    ready(Ok(Confirmed::Applied(())))
                },
                challenge: |claim| {
                    calls.borrow_mut().push("challenge");
                    assert_eq!(&claim, committed);
                    ready(Ok(Some(37)))
                },
                authorizes: |claim: &OperationContext, authority: &i32| {
                    calls.borrow_mut().push("authority");
                    assert_eq!(claim, committed);
                    *authority == 37
                },
            },
        )
        .await;
        assert_eq!(result, Ok(authorized.then_some(37)));
        assert_eq!(&claim, committed);
        let expected_clock = if expected_calls.contains(&"clock") {
            Some((51, start))
        } else if held {
            Some((417, start))
        } else if renew {
            None
        } else {
            Some((0, start))
        };
        assert_eq!(clock, expected_clock);
        assert_eq!(calls.into_inner(), expected_calls);
        assert!(placements.into_inner().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn provider_dispatch_polls_only_the_selected_challenge() {
    use cma_sandbox_ops::worker::{
        receiver_acquisition::select_receiver_dispatch,
        receiver_acquisition_rules::{ObservedProviderEntry, ReceiverDispatchSource},
    };
    use std::cell::Cell;
    use tokio::time::Instant;

    let deadline = Instant::now();
    let direct = select_receiver_dispatch::<_, u64, &str>(
        ObservedProviderEntry::Enter {
            deadline,
            stopped: Some(41u64),
        },
        async { panic!("direct provider entry polled the receiver") },
    )
    .await
    .unwrap();
    assert!(matches!(
        direct,
        Some(ReceiverDispatchSource::Provider { deadline: until, stopped: Some(41) }) if until == deadline
    ));

    let refused =
        select_receiver_dispatch::<u64, u64, &str>(ObservedProviderEntry::Refuse, async {
            panic!("a refused entry polled the receiver")
        })
        .await
        .unwrap();
    assert!(refused.is_none());

    let polls = Cell::new(0);
    let granted = select_receiver_dispatch::<u64, u64, &str>(
        ObservedProviderEntry::ChallengeReceiver,
        async {
            polls.set(polls.get() + 1);
            Ok(Some(ReceiverDispatchSource::Bound {
                deadline,
                receiver: 47,
            }))
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        granted,
        Some(ReceiverDispatchSource::Bound { deadline: until, receiver: 47 }) if until == deadline
    ));
    assert_eq!(polls.get(), 1);

    let unavailable = select_receiver_dispatch::<u64, u64, &str>(
        ObservedProviderEntry::ChallengeReceiver,
        async { Err("receiver unavailable") },
    )
    .await;
    assert!(matches!(unavailable, Err("receiver unavailable")));
}

#[tokio::test(start_paused = true)]
async fn receiver_entry_keeps_replay_and_fresh_observations_in_order() {
    use cma_operation_runner::fenced_timeout::PhaseBError;
    use cma_sandbox_ops::worker::{
        receiver_acquisition::{read_provider_entry, ProviderEntryPorts},
        receiver_acquisition_rules::ObservedProviderEntry,
    };
    use std::{cell::RefCell, time::Duration};
    use tokio::time::Instant;

    let active = lease(None, 600);
    let start = Instant::now();
    let placement_until = start + Duration::from_secs(1);
    for (replay, now, stopped, expected, events) in [
        (
            Ok(Some(31)),
            17,
            Ok(Some(41)),
            Ok(Some((Some(31), placement_until, None))),
            &["replay", "deadline"][..],
        ),
        (
            Ok(None),
            17,
            Ok(Some(41)),
            Ok(Some((None, start + Duration::from_millis(483), Some(41)))),
            &["replay", "admit", "clock", "placed", "probe"][..],
        ),
        (
            Ok(None),
            500,
            Ok(Some(41)),
            Ok(None),
            &["replay", "admit", "clock", "placed"][..],
        ),
        (
            Err("unavailable"),
            17,
            Ok(Some(41)),
            Err("unavailable"),
            &["replay"][..],
        ),
        (
            Ok(None),
            17,
            Err(PhaseBError::RetainedRuntimeUnverified),
            Err("unverified"),
            &["replay", "admit", "clock", "placed", "probe", "error"][..],
        ),
        (
            Ok(None),
            17,
            Err(PhaseBError::Fatal),
            Err("retained provider evidence could not be qualified"),
            &["replay", "admit", "clock", "placed", "probe", "error"][..],
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let mut clock = None;
        let result = read_provider_entry(
            &active,
            &mut clock,
            ProviderEntryPorts {
                replay: async {
                    calls.borrow_mut().push("replay");
                    replay
                },
                admit_unpublished: async {
                    calls.borrow_mut().push("admit");
                    Ok(false)
                },
                server_time: async {
                    calls.borrow_mut().push("clock");
                    Ok(now)
                },
                placement: || {
                    calls.borrow_mut().push("placed");
                    true
                },
                probe: |until| {
                    assert_eq!(until, start + Duration::from_millis(483));
                    async {
                        calls.borrow_mut().push("probe");
                        let result: Result<Option<i32>, PhaseBError<Duration, Instant>> = stopped;
                        result
                    }
                },
                replay_deadline: || {
                    calls.borrow_mut().push("deadline");
                    Some(placement_until)
                },
                provider_error: |detail: Option<&'static str>| {
                    calls.borrow_mut().push("error");
                    detail.unwrap_or("unverified")
                },
            },
        )
        .await;
        let actual = result.map(|entry| {
            entry.map(|entry| match entry.observed {
                ObservedProviderEntry::Enter { deadline, stopped } => {
                    (entry.replay, deadline, stopped)
                }
                _ => panic!("expected a provider entry"),
            })
        });
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner(), events);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_preparation_preserves_replay_and_fresh_read_order() {
    use cma_sandbox_domain::lease::MajorOpKind::{PauseSandbox, ReviveSandbox, UpdateSandboxImage};
    use cma_sandbox_ops::worker::receiver_acquisition::prepare_provider_entry;
    use std::{cell::RefCell, time::Duration};
    use tokio::time::{advance, Instant};

    let cases = [
        (
            ReviveSandbox,
            true,
            Ok(true),
            Ok(17),
            true,
            Ok(Some((false, None))),
            &[][..],
        ),
        (
            PauseSandbox,
            false,
            Ok(true),
            Ok(17),
            true,
            Ok(Some((true, None))),
            &["admit"][..],
        ),
        (
            ReviveSandbox,
            false,
            Ok(false),
            Ok(17),
            true,
            Ok(Some((false, Some(483)))),
            &["admit", "clock", "placement"][..],
        ),
        (
            UpdateSandboxImage,
            false,
            Ok(true),
            Ok(17),
            true,
            Ok(Some((true, Some(483)))),
            &["admit", "clock", "placement"][..],
        ),
        (
            ReviveSandbox,
            false,
            Ok(true),
            Ok(17),
            false,
            Ok(None),
            &["admit", "clock", "placement"][..],
        ),
        (
            ReviveSandbox,
            false,
            Err("admission"),
            Ok(17),
            true,
            Err("admission"),
            &["admit"][..],
        ),
        (
            ReviveSandbox,
            false,
            Ok(true),
            Err("clock"),
            true,
            Err("clock"),
            &["admit", "clock"][..],
        ),
    ];
    for (kind, replayed, admission, now_ms, placed, expected, order) in cases {
        let calls = RefCell::new(Vec::new());
        let start = Instant::now();
        let mut active = lease(None, 600);
        active.op_kind = kind;
        let mut clock = None;
        let actual = prepare_provider_entry(
            &active,
            replayed,
            &mut clock,
            async {
                calls.borrow_mut().push("admit");
                advance(Duration::from_millis(1)).await;
                admission
            },
            async {
                calls.borrow_mut().push("clock");
                assert_eq!(Instant::now(), start + Duration::from_millis(1));
                now_ms
            },
            || {
                calls.borrow_mut().push("placement");
                placed
            },
        )
        .await;
        assert_eq!(
            actual,
            expected.map(|value| value.map(|(unpublished, budget)| {
                (
                    unpublished,
                    budget.map(|ms| start + Duration::from_millis(1 + ms)),
                )
            }))
        );
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_rollback_reads_the_selected_clock_and_custody() {
    use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::worker::receiver_acquisition::prepare_receiver_rollback;
    use std::{cell::RefCell, future::ready, time::Duration};
    use tokio::time::Instant;

    let start = Instant::now();
    let cases = [
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::FencingRollback,
            None,
            500,
            true,
            Some(2),
            Ok(true),
            false,
            None,
            &[][..],
        ),
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            Some((100, start)),
            500,
            true,
            Some(2),
            Ok(true),
            false,
            Some(100),
            &[][..],
        ),
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            Some((499, start - Duration::from_millis(1))),
            0,
            true,
            Some(2),
            Ok(true),
            true,
            None,
            &["placement", "deadline", "reread"][..],
        ),
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            None,
            500,
            false,
            Some(2),
            Ok(false),
            false,
            Some(500),
            &["clock", "placement"][..],
        ),
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            None,
            500,
            true,
            Some(2),
            Ok(true),
            true,
            None,
            &["clock", "placement", "deadline", "reread"][..],
        ),
        (
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing,
            None,
            500,
            true,
            Some(3),
            Ok(false),
            true,
            None,
            &["clock", "placement", "deadline", "reread"][..],
        ),
        (
            MajorOpKind::ClaimPreparedSandbox,
            OpExecPhase::Executing,
            Some((100, start)),
            500,
            true,
            None,
            Ok(false),
            true,
            Some(100),
            &["placement", "predecessor", "reread"][..],
        ),
    ];
    for (kind, phase, mut clock, now_ms, placed, owner, result, fenced, clock_ms, order) in cases {
        let calls = RefCell::new(Vec::new());
        let mut active = lease(Some(6), 600);
        active.op_kind = kind;
        active.phase = phase;
        let original = context(active, 2);
        let mut claim = original.clone();
        let mut observed = original.clone();
        observed.lease.phase = OpExecPhase::FencingRollback;
        observed.lease.lease_until_ms = 601;
        observed.owner_epoch = owner.unwrap_or(2);
        let actual = prepare_receiver_rollback(
            &mut claim,
            &mut clock,
            async {
                calls.borrow_mut().push("clock");
                Ok::<_, &str>(now_ms)
            },
            || {
                calls.borrow_mut().push("placement");
                placed
            },
            |candidate| {
                calls.borrow_mut().push("deadline");
                assert_eq!(candidate, original);
                ready(Ok(Confirmed::Applied(RollbackCause::Deadline)))
            },
            |candidate| {
                calls.borrow_mut().push("predecessor");
                assert_eq!(candidate, original);
                ready(Ok(Confirmed::Replayed(RollbackCause::Deadline)))
            },
            |sandbox| {
                calls.borrow_mut().push("reread");
                assert_eq!(sandbox, original.sandbox_id);
                ready(Ok(owner.map(|_| observed.clone())))
            },
        )
        .await;
        assert_eq!(actual, result);
        let mut expected = original;
        if fenced {
            expected.lease.phase = OpExecPhase::FencingRollback;
            if result == Ok(true) {
                expected = observed;
            }
        }
        assert_eq!(claim, expected);
        assert_eq!(clock, clock_ms.map(|ms| (ms, start)));
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_claim_qualifies_only_after_rollback_readback() {
    use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::receiver_acquisition::{
        qualify_receiver_claim, ReceiverQualificationPorts,
    };
    use std::{cell::RefCell, collections::VecDeque, future::ready};

    let original = context(lease(Some(6), 600), 2);
    let mut locally_fenced = original.clone();
    locally_fenced.lease.phase = OpExecPhase::FencingRollback;
    let mut reread = locally_fenced.clone();
    reread.lease.lease_until_ms = 601;
    let mut provider = reread.clone();
    provider.lease.lease_until_ms = 602;
    let complete = [
        "clock",
        "placement",
        "fence",
        "reread",
        "confirm",
        "placement",
        "provider",
        "placement",
    ];
    let cases = [
        (
            Ok(Some(reread.clone())),
            &[true, true, true][..],
            Ok(true),
            &provider,
            &complete[..],
        ),
        (
            Ok(Some(reread.clone())),
            &[true, true, false][..],
            Ok(false),
            &provider,
            &complete[..],
        ),
        (
            Ok(None),
            &[true][..],
            Ok(false),
            &locally_fenced,
            &complete[..4],
        ),
        (
            Err("readback unavailable"),
            &[true][..],
            Err("readback unavailable"),
            &locally_fenced,
            &complete[..4],
        ),
    ];
    for (reread_result, placements, expected, expected_context, order) in cases {
        let mut claim = original.clone();
        let placements = RefCell::new(VecDeque::from(placements.to_vec()));
        let calls = RefCell::new(Vec::new());
        let mut clock = None;
        let result = qualify_receiver_claim(
            &mut claim,
            &mut clock,
            ReceiverQualificationPorts {
                server_time: async {
                    calls.borrow_mut().push("clock");
                    Ok(500)
                },
                placement: || {
                    calls.borrow_mut().push("placement");
                    placements.borrow_mut().pop_front().unwrap()
                },
                fence_deadline: |observed| {
                    calls.borrow_mut().push("fence");
                    assert_eq!(observed, original);
                    ready(Ok(Confirmed::Applied(RollbackCause::Deadline)))
                },
                fence_predecessor: |_| async { panic!("a Revive must use the deadline fence") },
                reread: |sandbox| {
                    calls.borrow_mut().push("reread");
                    assert_eq!(sandbox, original.sandbox_id);
                    ready(reread_result)
                },
                confirm: |observed| {
                    calls.borrow_mut().push("confirm");
                    assert_eq!(observed, reread);
                    ready(Ok(Confirmed::Applied(())))
                },
                qualify: |observed| {
                    calls.borrow_mut().push("provider");
                    assert_eq!(observed, reread);
                    ready(Ok(provider.clone()))
                },
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(&claim, expected_context);
        assert_eq!(clock, None);
        assert!(placements.into_inner().is_empty());
        assert_eq!(calls.into_inner(), order);
    }
}

#[tokio::test]
async fn receiver_observation_keeps_the_qualified_claim_after_placement_loss() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::receiver_acquisition::qualify_placed_receiver;
    use std::{cell::RefCell, collections::VecDeque, future::ready};

    let cases = [
        (
            Err("store"),
            Ok(true),
            &[][..],
            Err("store"),
            false,
            &["confirm"][..],
        ),
        (
            Ok(Confirmed::Superseded),
            Ok(true),
            &[][..],
            Ok(false),
            false,
            &["confirm"][..],
        ),
        (
            Ok(Confirmed::Applied(())),
            Ok(true),
            &[false][..],
            Ok(false),
            false,
            &["confirm", "placement"][..],
        ),
        (
            Ok(Confirmed::Applied(())),
            Err("provider"),
            &[true][..],
            Err("provider"),
            false,
            &["confirm", "placement", "provider"][..],
        ),
        (
            Ok(Confirmed::Replayed(())),
            Ok(true),
            &[true, false][..],
            Ok(false),
            true,
            &["confirm", "placement", "provider", "placement"][..],
        ),
        (
            Ok(Confirmed::Replayed(())),
            Ok(true),
            &[true, true][..],
            Ok(true),
            true,
            &["confirm", "placement", "provider", "placement"][..],
        ),
    ];
    let original = context(lease(None, 100), 2);
    let qualified = context(lease(None, 200), 3);
    for (confirmation, response, placements, expected, replaced, order) in cases {
        let calls = RefCell::new(Vec::new());
        let placements = RefCell::new(VecDeque::from(placements.to_vec()));
        let mut claim = original.clone();
        let observed = qualify_placed_receiver(
            &mut claim,
            |claim| {
                assert_eq!(claim, original);
                calls.borrow_mut().push("confirm");
                ready(confirmation)
            },
            |claim| {
                assert_eq!(claim, original);
                calls.borrow_mut().push("provider");
                ready(response.map(|_| qualified.clone()))
            },
            || {
                calls.borrow_mut().push("placement");
                placements.borrow_mut().pop_front().unwrap()
            },
        )
        .await;
        assert_eq!(observed, expected);
        assert_eq!(&claim, if replaced { &qualified } else { &original });
        assert!(placements.into_inner().is_empty());
        assert_eq!(calls.into_inner(), order);
    }
}

#[test]
fn receiver_authority_requires_the_owner_window_and_exact_target() {
    use cma_operation_runner::receiver::WorkerReceiverAuthority;
    use cma_runtime_wire::owner_protocol::{SandboxOwnerToken, OWNER_PROTOCOL_VERSION};
    use cma_sandbox_domain::lease::MajorOpKind::{
        ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox, ReviveSandbox,
    };
    use cma_sandbox_ops::worker::{
        receiver_acquisition::authorize_receiver,
        receiver_acquisition_rules::ReceiverAuthorityObservation as Observation,
    };
    use std::cell::Cell;

    let home = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ";
    let alternate_home = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPZ";
    let mut claim = context(lease(None, 200), 2);
    claim.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-old".into(),
        boot_id: "boot-one".into(),
        home_identity: home.into(),
    };
    let matching = WorkerReceiverAuthority {
        token: SandboxOwnerToken {
            protocol: OWNER_PROTOCOL_VERSION,
            member: "member-one",
            epoch: 2,
            sandbox: "sbx_authority",
            generation: 1,
            boot: "boot-one",
            home,
        },
        handle: "runtime-old",
    };
    claim.lease.op_kind = PauseSandbox;
    for token in [
        SandboxOwnerToken {
            protocol: 0,
            ..matching.token
        },
        SandboxOwnerToken {
            generation: 0,
            ..matching.token
        },
        SandboxOwnerToken {
            member: "member-two",
            ..matching.token
        },
        SandboxOwnerToken {
            epoch: 3,
            ..matching.token
        },
        SandboxOwnerToken {
            sandbox: "sbx_other",
            ..matching.token
        },
        SandboxOwnerToken {
            home: "malformed",
            ..matching.token
        },
    ] {
        assert!(!authorize_receiver(
            claim.receiver_claim(),
            Observation::Bound(WorkerReceiverAuthority { token, ..matching }),
            || panic!("invalid owner sampled the deadline"),
        ));
    }
    assert!(!authorize_receiver(
        claim.receiver_claim(),
        Observation::Bound(WorkerReceiverAuthority {
            handle: "",
            ..matching
        }),
        || panic!("missing receiver handle sampled the deadline"),
    ));
    for (observed, expected) in [
        (matching, true),
        (
            WorkerReceiverAuthority {
                handle: "runtime-other",
                ..matching
            },
            false,
        ),
        (
            WorkerReceiverAuthority {
                token: SandboxOwnerToken {
                    generation: 2,
                    ..matching.token
                },
                ..matching
            },
            false,
        ),
        (
            WorkerReceiverAuthority {
                token: SandboxOwnerToken {
                    boot: "boot-two",
                    ..matching.token
                },
                ..matching
            },
            false,
        ),
        (
            WorkerReceiverAuthority {
                token: SandboxOwnerToken {
                    home: alternate_home,
                    ..matching.token
                },
                ..matching
            },
            false,
        ),
    ] {
        let calls = Cell::new(0);
        assert_eq!(
            authorize_receiver(claim.receiver_claim(), Observation::Bound(observed), || {
                calls.set(calls.get() + 1);
                1
            }),
            expected
        );
        assert_eq!(calls.get(), 1);
    }
    assert!(!authorize_receiver(
        claim.receiver_claim(),
        Observation::Bound(matching),
        || 0
    ));
    claim.lease.op_kind = ReviveSandbox;
    let unrelated_handle = WorkerReceiverAuthority {
        handle: "routine-revive",
        ..matching
    };
    assert!(authorize_receiver(
        claim.receiver_claim(),
        Observation::Bound(unrelated_handle),
        || 1
    ));

    claim.lease.op_kind = ProvisionSandbox;
    assert!(!authorize_receiver(
        claim.receiver_claim(),
        Observation::UndispatchedCreate,
        || panic!("retained target sampled the cold Create deadline"),
    ));
    for (claim_object, controller, expected) in [
        (None, None, true),
        (Some(("claim", "uid")), None, false),
        (None, Some(("controller", "uid")), false),
    ] {
        let mut observed = claim.receiver_claim();
        observed.target = ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: claim_object,
            controller,
        };
        if expected {
            assert!(authorize_receiver(
                observed,
                Observation::UndispatchedCreate,
                || 1
            ));
            assert!(!authorize_receiver(
                observed,
                Observation::UndispatchedCreate,
                || 0
            ));
        } else {
            assert!(!authorize_receiver(
                observed,
                Observation::UndispatchedCreate,
                || { panic!("allocated target sampled the undispatched Create deadline") }
            ));
        }
    }
    claim.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: None,
        controller: None,
    };
    claim.lease.op_kind = ClaimPreparedSandbox;
    assert!(!authorize_receiver(
        claim.receiver_claim(),
        Observation::UndispatchedCreate,
        || panic!("prepared Create sampled the cold Create deadline")
    ));
}

#[tokio::test]
async fn scoped_receiver_readback_rechecks_only_renewed_custody() {
    use cma_sandbox_ops::worker::receiver_acquisition::read_scoped_receiver;
    use std::{cell::RefCell, collections::VecDeque};
    let expected = context(lease(None, 200), 2);
    let renewed = context(lease(None, 201), 2);
    let displaced = context(lease(None, 201), 3);
    let shorter = context(lease(None, 199), 2);
    let sandbox = "sbx_authority";
    let member = "member-one";
    let cases = [
        (
            sandbox,
            member,
            &[false][..],
            Ok(Some(renewed.clone())),
            Ok(None),
            &["placement"][..],
        ),
        (
            "sbx_foreign",
            member,
            &[true][..],
            Ok(Some(renewed.clone())),
            Ok(None),
            &["placement"][..],
        ),
        (
            sandbox,
            "member-two",
            &[true][..],
            Ok(Some(renewed.clone())),
            Ok(None),
            &["placement"][..],
        ),
        (
            sandbox,
            member,
            &[true][..],
            Err("Store failed"),
            Err("Store failed"),
            &["placement", "read"][..],
        ),
        (
            sandbox,
            member,
            &[true][..],
            Ok(None),
            Ok(None),
            &["placement", "read"][..],
        ),
        (
            sandbox,
            member,
            &[true][..],
            Ok(Some(displaced)),
            Ok(None),
            &["placement", "read"][..],
        ),
        (
            sandbox,
            member,
            &[true][..],
            Ok(Some(shorter)),
            Ok(None),
            &["placement", "read"][..],
        ),
        (
            sandbox,
            member,
            &[true, false][..],
            Ok(Some(renewed.clone())),
            Ok(None),
            &["placement", "read", "placement"][..],
        ),
        (
            sandbox,
            member,
            &[true, true][..],
            Ok(Some(renewed.clone())),
            Ok(Some(renewed.clone())),
            &["placement", "read", "placement"][..],
        ),
    ];
    for (parent, owner, placements, record, result, order) in cases {
        let calls = RefCell::new(Vec::new());
        let placements = RefCell::new(VecDeque::from(placements.to_vec()));
        let actual = read_scoped_receiver(
            parent,
            owner,
            &expected,
            || {
                calls.borrow_mut().push("placement");
                placements.borrow_mut().pop_front().unwrap()
            },
            async {
                calls.borrow_mut().push("read");
                record
            },
        )
        .await;
        assert_eq!(actual, result);
        assert_eq!(calls.into_inner(), order);
        assert!(placements.into_inner().is_empty());
    }
}

#[test]
fn confirmed_receiver_requires_the_exact_target_before_placement() {
    use cma_operation_runner::receiver::{ReceiverIdentity, WorkerReceiverAuthority};
    use cma_runtime_wire::owner_protocol::{SandboxOwnerToken, OWNER_PROTOCOL_VERSION};
    use cma_sandbox_ops::worker::receiver_acquisition::confirm_receiver_target;
    use std::cell::Cell;

    let owner = SandboxOwnerToken {
        protocol: OWNER_PROTOCOL_VERSION,
        member: "member-one",
        epoch: 2,
        sandbox: "sbx_first",
        generation: 3,
        boot: "boot-one",
        home: "home-one",
    };
    let requested = ReceiverIdentity {
        runtime: "runtime-one",
        boot: "boot-one",
        home: "home-one",
    };
    let observed = WorkerReceiverAuthority {
        handle: requested.runtime,
        token: owner,
    };
    for changed in [
        WorkerReceiverAuthority {
            handle: "runtime-two",
            ..observed
        },
        WorkerReceiverAuthority {
            token: SandboxOwnerToken {
                sandbox: "sbx_other",
                ..owner
            },
            ..observed
        },
        WorkerReceiverAuthority {
            token: SandboxOwnerToken {
                generation: 4,
                ..owner
            },
            ..observed
        },
        WorkerReceiverAuthority {
            token: SandboxOwnerToken {
                boot: "boot-two",
                ..owner
            },
            ..observed
        },
        WorkerReceiverAuthority {
            token: SandboxOwnerToken {
                home: "home-two",
                ..owner
            },
            ..observed
        },
    ] {
        assert!(!confirm_receiver_target(
            "sbx_first",
            3,
            requested,
            changed,
            || { panic!("foreign receiver sampled placement") }
        ));
    }
    for placement in [true, false] {
        let observations = Cell::new(0);
        assert_eq!(
            confirm_receiver_target("sbx_first", 3, requested, observed, || {
                observations.set(observations.get() + 1);
                placement
            }),
            placement
        );
        assert_eq!(observations.get(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn renewed_receiver_reads_the_two_live_windows_in_order() {
    use cma_operation_runner::receiver::{
        ReceiverAcknowledgement, ReceiverIdentity, RetainedReceiver,
    };
    use cma_sandbox_ops::worker::receiver_acquisition::observe_renewed_receiver;
    use std::{collections::VecDeque, time::Duration};
    use tokio::time::Instant;

    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let ack = |epoch| ReceiverAcknowledgement {
        protocol: 1,
        member: "member",
        epoch,
        sandbox: "sandbox",
        receiver: RetainedReceiver {
            generation: 3,
            identity: ReceiverIdentity {
                runtime: "runtime",
                boot: "boot",
                home: "home",
            },
        },
    };
    for (placed, epoch, previous, renewed, samples, expected) in [
        (false, 2, 10, 11, &[][..], None),
        (true, 3, 10, 11, &[][..], None),
        (true, 2, 10, 11, &[10][..], None),
        (true, 2, 10, 11, &[9, 11][..], None),
        (true, 2, 10, 11, &[9, 10][..], Some(11)),
        (true, 2, 10, 10, &[8, 9][..], Some(10)),
    ] {
        let mut samples: VecDeque<_> = samples.iter().copied().map(at).collect();
        assert_eq!(
            observe_renewed_receiver(
                placed,
                ack(2),
                ack(epoch),
                at(previous),
                at(renewed),
                || { samples.pop_front().unwrap() }
            ),
            expected.map(at),
        );
        assert!(samples.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn receiver_retry_observes_placement_only_without_store_progress() {
    use cma_sandbox_ops::worker::receiver_acquisition::observed_receiver_renewal_progress;
    use std::{cell::Cell, time::Duration};
    use tokio::time::Instant;

    let original = Instant::now() + Duration::from_secs(1);
    assert!(observed_receiver_renewal_progress(10, 11, original, || {
        panic!("an advanced Store lease sampled placement")
    }));
    for (after, current, expected) in [
        (10, None, false),
        (10, Some(original - Duration::from_nanos(1)), false),
        (10, Some(original), false),
        (9, Some(original), false),
        (10, Some(original + Duration::from_nanos(1)), true),
        (9, Some(original + Duration::from_nanos(1)), true),
    ] {
        let reads = Cell::new(0);
        assert_eq!(
            observed_receiver_renewal_progress(10, after, original, || {
                reads.set(reads.get() + 1);
                current
            }),
            expected,
        );
        assert_eq!(reads.get(), 1);
    }
}
