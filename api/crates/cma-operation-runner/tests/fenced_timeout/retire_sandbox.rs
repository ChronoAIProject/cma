use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::{
    retire_sandbox::{execute_retire_sandbox, RetireSandboxPort},
    retire_sandbox_rules::{retirement_progress, RetireSandboxTarget, RetirementPublication},
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use tokio::sync::Notify;

#[derive(Debug, PartialEq, Eq)]
struct Call {
    stage: &'static str,
    sandbox: String,
    owner: String,
    operation: String,
    fence: u64,
}

struct RecordingStore {
    sealed: Result<(), &'static str>,
    published: Result<RetirementPublication, &'static str>,
    calls: Mutex<Vec<Call>>,
    seal_release: Option<Notify>,
}

#[test]
fn retirement_keeps_the_first_error_and_counts_only_terminal_rows() {
    let retired = RetirementPublication::Retired {
        purge_after: "original-deadline".into(),
    };
    let mut progress = Ok(0);
    for (result, expected) in [
        (Ok(RetirementPublication::Pending), Ok(0)),
        (Ok(retired.clone()), Ok(1)),
        (Ok(RetirementPublication::Superseded), Ok(1)),
        (Err("first"), Err("first")),
        (Ok(retired.clone()), Err("first")),
        (Err("later"), Err("first")),
        (Ok(RetirementPublication::StaleFence), Err("first")),
    ] {
        progress = retirement_progress(progress, result);
        assert_eq!(progress, expected);
    }
    assert_eq!(
        retirement_progress::<()>(Ok(usize::MAX), Ok(retired)),
        Ok(usize::MAX)
    );
}

impl RecordingStore {
    fn record(&self, stage: &'static str, target: &RetireSandboxTarget<'_, String, String>) {
        self.calls.lock().unwrap().push(Call {
            stage,
            sandbox: (*target.sandbox).clone(),
            owner: (*target.owner).clone(),
            operation: target.operation_id.into(),
            fence: target.write_fence,
        });
    }
}

impl RetireSandboxPort for RecordingStore {
    type Sandbox = String;
    type Owner = String;
    type Error = &'static str;

    async fn seal(
        &self,
        target: &RetireSandboxTarget<'_, String, String>,
    ) -> Result<(), &'static str> {
        self.record("seal", target);
        if let Some(release) = &self.seal_release {
            release.notified().await;
        }
        self.sealed
    }

    async fn publish(
        &self,
        target: &RetireSandboxTarget<'_, String, String>,
    ) -> Result<RetirementPublication, &'static str> {
        self.record("publish", target);
        self.published.clone()
    }
}

#[tokio::test]
async fn retirement_seals_before_publication_with_the_discovered_writer() {
    let sandbox = String::from("admitted-sandbox");
    let owner = String::from("original-owner");
    let expired = ActiveOpLease::successor(
        None,
        "retire-original".into(),
        MajorOpKind::RetireSandbox,
        "prior-member".into(),
        1_000,
    )
    .unwrap();
    let lease = expired.take_over("new-member".into(), 50_000).unwrap();
    assert_eq!(lease.originating_fence(), 1);
    assert_eq!(lease.op_fence, 2);
    let call = |stage| Call {
        stage,
        sandbox: "admitted-sandbox".into(),
        owner: "original-owner".into(),
        operation: "retire-original".into(),
        fence: 2,
    };
    for (needs_seal, sealed, published, expected, calls) in [
        (
            true,
            Ok(()),
            Ok(RetirementPublication::Retired {
                purge_after: "original-deadline".into(),
            }),
            Ok(RetirementPublication::Retired {
                purge_after: "original-deadline".into(),
            }),
            vec![call("seal"), call("publish")],
        ),
        (
            true,
            Err("seal unavailable"),
            Ok(RetirementPublication::Retired {
                purge_after: "original-deadline".into(),
            }),
            Err("seal unavailable"),
            vec![call("seal")],
        ),
        (
            true,
            Ok(()),
            Err("publication unavailable"),
            Err("publication unavailable"),
            vec![call("seal"), call("publish")],
        ),
        (
            false,
            Err("already sealed"),
            Ok(RetirementPublication::Pending),
            Ok(RetirementPublication::Pending),
            vec![call("publish")],
        ),
        (
            false,
            Err("already sealed"),
            Ok(RetirementPublication::StaleFence),
            Ok(RetirementPublication::StaleFence),
            vec![call("publish")],
        ),
        (
            false,
            Err("already sealed"),
            Ok(RetirementPublication::Superseded),
            Ok(RetirementPublication::Superseded),
            vec![call("publish")],
        ),
    ] {
        let store = RecordingStore {
            sealed,
            published,
            calls: Mutex::new(Vec::new()),
            seal_release: None,
        };
        assert_eq!(
            execute_retire_sandbox(&store, &sandbox, &owner, &lease, needs_seal).await,
            expected
        );
        assert_eq!(store.calls.into_inner().unwrap(), calls);
    }

    let store = RecordingStore {
        sealed: Ok(()),
        published: Ok(RetirementPublication::Retired {
            purge_after: "original-deadline".into(),
        }),
        calls: Mutex::new(Vec::new()),
        seal_release: Some(Notify::new()),
    };
    let work = execute_retire_sandbox(&store, &sandbox, &owner, &lease, true);
    let mut work = std::pin::pin!(work);
    tokio::select! {
        biased;
        result = &mut work => panic!("publication completed before the seal reply: {result:?}"),
        () = async {} => {}
    }
    assert_eq!(*store.calls.lock().unwrap(), [call("seal")]);
    store.seal_release.as_ref().unwrap().notify_one();
    assert_eq!(
        work.await,
        Ok(RetirementPublication::Retired {
            purge_after: "original-deadline".into()
        })
    );
    assert_eq!(
        *store.calls.lock().unwrap(),
        [call("seal"), call("publish")]
    );
}

#[test]
fn retirement_source_requires_the_current_writer() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_publication_source, RetirementFence, RetirementPublicationSource,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let original = ActiveOpLease::successor(
        None,
        "retirement".into(),
        MajorOpKind::RetireSandbox,
        "original-holder".into(),
        1_000,
    )
    .unwrap();
    let successor = original.take_over("successor".into(), 31_000).unwrap();
    assert_eq!((successor.originating_fence(), successor.op_fence), (1, 2));
    assert_eq!(successor.deadline_at_ms, 31_000);
    assert!(matches!(
        retirement_publication_source(
            RetirementFence::Stale,
            None,
            SandboxStatus::Active,
            "wrong-operation",
        ),
        RetirementPublicationSource::StaleFence
    ));
    assert!(matches!(
        retirement_publication_source(
            RetirementFence::Current,
            Some(&successor),
            SandboxStatus::Retiring,
            "retirement",
        ),
        RetirementPublicationSource::Retiring(lease) if lease == &successor
    ));
    assert!(matches!(
        retirement_publication_source(
            RetirementFence::Current,
            Some(&successor),
            SandboxStatus::Retired,
            "retirement",
        ),
        RetirementPublicationSource::Retired(lease) if lease == &successor
    ));
    assert!(matches!(
        retirement_publication_source(
            RetirementFence::Current,
            Some(&successor),
            SandboxStatus::Retiring,
            "different",
        ),
        RetirementPublicationSource::Superseded
    ));
}

#[test]
fn retirement_waits_for_all_three_finality_reads() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_finality_action, RetirementFinality, RetirementFinalityAction,
    };
    use RetirementFinalityAction::*;

    let no_evidence = RetirementFinality::default();
    let debts_clear = RetirementFinality {
        debts_closed: Some(true),
        ..no_evidence
    };
    let pool_clear = RetirementFinality {
        pool_cleanup_pending: Some(false),
        ..debts_clear
    };
    for (observed, action) in [
        (no_evidence, ReadDebts),
        (
            RetirementFinality {
                archive_pending: Some(false),
                ..no_evidence
            },
            ReadDebts,
        ),
        (
            RetirementFinality {
                debts_closed: Some(false),
                ..pool_clear
            },
            Pending,
        ),
        (debts_clear, ReadPoolCleanup),
        (
            RetirementFinality {
                pool_cleanup_pending: Some(true),
                archive_pending: Some(false),
                ..debts_clear
            },
            Pending,
        ),
        (pool_clear, ReadArchive),
        (
            RetirementFinality {
                archive_pending: Some(true),
                ..pool_clear
            },
            Pending,
        ),
        (
            RetirementFinality {
                archive_pending: Some(false),
                ..pool_clear
            },
            WriteRetired,
        ),
    ] {
        assert_eq!(retirement_finality_action(observed), action);
    }
}

#[test]
fn retirement_readback_requires_the_exact_postimage() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_readback_matches, RetirementIdentity,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let identity = RetirementIdentity {
        sandbox: "sandbox",
        owner: "owner",
        operation: "retirement",
        write_fence: 9,
    };
    let deadline = "2027-01-01T03:04:05Z";
    assert!(retirement_readback_matches(
        identity,
        deadline,
        identity,
        SandboxStatus::Retired,
        Some(deadline),
    ));
    for foreign in [
        RetirementIdentity {
            sandbox: "different-sandbox",
            ..identity
        },
        RetirementIdentity {
            owner: "different-owner",
            ..identity
        },
        RetirementIdentity {
            operation: "different-retirement",
            ..identity
        },
        RetirementIdentity {
            write_fence: 8,
            ..identity
        },
    ] {
        assert!(!retirement_readback_matches(
            identity,
            deadline,
            foreign,
            SandboxStatus::Retired,
            Some(deadline),
        ));
    }
    for (status, stored) in [
        (SandboxStatus::Retiring, Some(deadline)),
        (SandboxStatus::Retired, None),
        (SandboxStatus::Retired, Some("2027-01-01T03:04:06Z")),
    ] {
        assert!(!retirement_readback_matches(
            identity, deadline, identity, status, stored,
        ));
    }
}

#[test]
fn retirement_seal_preserves_origin_across_takeover() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_seal_action, RetirementIdentity, RetirementSealAction,
        RetirementSealObservation, RetirementSealPrefix,
    };
    use RetirementSealAction::*;

    let receipt = RetirementIdentity {
        sandbox: "sandbox",
        owner: "owner",
        operation: "original",
        write_fence: 4,
    };
    let prefix = RetirementSealPrefix {
        receipt,
        parent: RetirementIdentity {
            write_fence: 9,
            ..receipt
        },
        kind: MajorOpKind::RetireSandbox,
    };
    let observed = RetirementSealObservation {
        prefix,
        origin: None,
        slot_released: None,
    };
    assert_eq!(retirement_seal_action(observed), ReadOrigin);
    let origin = RetirementSealObservation {
        origin: Some(4),
        ..observed
    };
    assert_eq!(retirement_seal_action(origin), ReadSlotRelease);
    let exact = RetirementSealObservation {
        slot_released: Some(Ok(true)),
        ..origin
    };
    assert_eq!(retirement_seal_action(exact), ReadExpectedDebts);
    for refused in [
        RetirementSealObservation {
            origin: Some(9),
            ..exact
        },
        RetirementSealObservation {
            slot_released: Some(Err(1u8)),
            ..exact
        },
        RetirementSealObservation {
            slot_released: Some(Err(2u8)),
            ..exact
        },
        RetirementSealObservation {
            slot_released: Some(Ok(false)),
            ..exact
        },
    ] {
        assert_eq!(retirement_seal_action(refused), Refused);
    }
    for foreign in [
        RetirementIdentity {
            sandbox: "other",
            ..receipt
        },
        RetirementIdentity {
            owner: "other",
            ..receipt
        },
        RetirementIdentity {
            operation: "other",
            ..receipt
        },
        RetirementIdentity {
            write_fence: 0,
            ..receipt
        },
        RetirementIdentity {
            write_fence: 10,
            ..receipt
        },
    ] {
        assert_eq!(
            retirement_seal_action(RetirementSealObservation {
                prefix: RetirementSealPrefix {
                    receipt: foreign,
                    ..prefix
                },
                ..observed
            }),
            Refused,
        );
    }
}

#[test]
fn retirement_sweep_reserves_only_eligible_rows() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_cursor, retirement_sweep_gate, RetirementCursor, RetirementSweepAction,
        RetirementSweepStage,
    };
    use RetirementSweepAction::*;
    use RetirementSweepStage::*;

    for (observed, expected) in [
        (Registration(None), Finish),
        (
            Registration(Some("retirement-store")),
            ReadPage("retirement-store"),
        ),
        (PageRows(0), Finish),
        (PageRows(1), ReadPolicy),
        (
            Row {
                placement: None,
                reservation: None,
            },
            SkipRow,
        ),
        (
            Row {
                placement: Some(false),
                reservation: Some(Some(11)),
            },
            SkipRow,
        ),
        (
            Row {
                placement: Some(true),
                reservation: None,
            },
            ReserveSlot,
        ),
        (
            Row {
                placement: Some(true),
                reservation: Some(None),
            },
            SkipRow,
        ),
        (
            Row {
                placement: Some(true),
                reservation: Some(Some(11)),
            },
            ExecuteRow(11),
        ),
    ] {
        assert_eq!(retirement_sweep_gate(observed), expected);
    }

    let stored = "last-row";
    assert_eq!(
        retirement_cursor(None::<RetirementCursor<'_, &str>>, 3),
        None
    );
    for (revision, expected) in [(2, None), (3, Some(&stored)), (4, None)] {
        assert_eq!(
            retirement_cursor(
                Some(RetirementCursor {
                    cursor: &stored,
                    placement_revision: revision
                }),
                3
            ),
            expected,
        );
    }
}

#[test]
fn retirement_terminal_records_only_a_confirmed_write() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_terminal_action, retirement_write, RetirementFence, RetirementTerminalAction,
        RetirementTerminalStage, RetirementWrite,
    };
    use cma_sandbox_domain::status::SandboxStatus;
    use RetirementTerminalAction as Action;
    use RetirementTerminalStage as Stage;

    let result = RetirementPublication::Retired {
        purge_after: "stored-purge".into(),
    };
    for (observed, expected) in [
        (Stage::Parent(None), Action::Superseded),
        (Stage::Parent(Some(17)), Action::CheckParent(17)),
        (
            Stage::Written(RetirementFence::Current),
            Action::RecordEvent,
        ),
        (Stage::Written(RetirementFence::Stale), Action::StaleFence),
        (
            Stage::Written(RetirementFence::Superseded),
            Action::Superseded,
        ),
        (Stage::Replay(None), Action::MissingDeadline),
        (
            Stage::Replay(Some("retained".into())),
            Action::Replay("retained".into()),
        ),
        (
            Stage::Uncertain(&RetirementPublication::Pending),
            Action::Unconfirmed,
        ),
        (Stage::Uncertain(&result), Action::ReadEnd("stored-purge")),
        (Stage::Readback(None), Action::Unconfirmed),
        (Stage::Readback(Some(32)), Action::CheckReadback(32)),
    ] {
        assert_eq!(retirement_terminal_action(observed), expected);
    }

    assert_eq!(
        retirement_write("sandbox", 9, i64::MAX - 1, "now", "later"),
        Some(RetirementWrite {
            sandbox: "sandbox",
            write_fence: 9,
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired,
            revision: i64::MAX,
            at: "now",
            purge_after: "later",
        })
    );
    assert_eq!(
        retirement_write("sandbox", 9, i64::MAX, "now", "later"),
        None
    );
}

#[test]
fn retirement_home_plan_keeps_the_exact_stored_evidence() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_home_fields, retirement_home_plan, RetirementHomeCleanup, RetirementHomeFields,
        RetirementHomePlan,
    };
    use RetirementHomeCleanup::*;

    assert_eq!(
        retirement_home_fields(Some((&17, true)), Some(&29)),
        RetirementHomeFields {
            primary: None,
            superseded: Some(&29)
        }
    );
    assert_eq!(
        retirement_home_fields(Some((&17, false)), None),
        RetirementHomeFields {
            primary: Some(&17),
            superseded: None
        }
    );
    for (retained, attachment, cleanup, native_cleaned) in [
        (None, Some((7, true)), Keep, false),
        (Some(true), Some((7, true)), Keep, true),
        (Some(false), None, RecordReservation, true),
        (Some(false), Some((7, false)), RecordReservation, true),
        (Some(false), Some((7, true)), RecordAttachment(7), true),
    ] {
        assert_eq!(
            retirement_home_plan(retained, attachment),
            RetirementHomePlan {
                cleanup,
                native_cleaned,
                home_released: true
            }
        );
    }
}

#[test]
fn retirement_home_write_keeps_reservation_attachment_and_error() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_home_write, RetirementCleanupWrite, RetirementNativeHome,
    };

    let original = || RetirementNativeHome {
        request: &"request",
        claim: Some(&"claim"),
        cleanup_present: false,
    };
    let attached = retirement_home_write(
        Some(original()),
        false,
        Some(("attachment", true)),
        |attachment| Ok::<_, &str>((attachment, "constructed")),
    )
    .unwrap();
    assert!(attached.released);
    let attached = attached.native.unwrap();
    assert!(attached.cleaned);
    assert!(matches!(
        attached.cleanup,
        RetirementCleanupWrite::Attachment(("attachment", "constructed"))
    ));

    let reservation = retirement_home_write(
        Some(original()),
        true,
        Some(("attachment", true)),
        |_| -> Result<(), &str> { panic!("a released Home has no live attachment") },
    )
    .unwrap();
    assert!(matches!(
        reservation.native.unwrap().cleanup,
        RetirementCleanupWrite::Reservation {
            request: &"request",
            claim: Some(&"claim")
        }
    ));

    let retained = retirement_home_write(
        Some(RetirementNativeHome {
            cleanup_present: true,
            ..original()
        }),
        false,
        Some(("attachment", true)),
        |_| -> Result<(), &str> { panic!("retained cleanup must win") },
    )
    .unwrap();
    assert!(matches!(
        retained.native.unwrap().cleanup,
        RetirementCleanupWrite::Keep
    ));

    let refused =
        retirement_home_write(Some(original()), false, Some(("attachment", true)), |_| {
            Err::<(), _>("original error")
        });
    assert!(matches!(refused, Err("original error")));
}

#[test]
fn retirement_home_validates_preimage_then_exact_postimage() {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::retirement_home_commit;

    let invalid = |home: &u64| if *home == 8 { Err("invalid") } else { Ok(()) };
    assert_eq!(
        retirement_home_commit(5, invalid, |home| Ok(home + 1)),
        Ok(6)
    );
    assert_eq!(
        retirement_home_commit(5, invalid, |home| Ok(home + 3)),
        Err("invalid")
    );
    assert_eq!(
        retirement_home_commit(5, invalid, |_| Err("cleanup")),
        Err("cleanup")
    );
    assert_eq!(
        retirement_home_commit(8, invalid, |_| panic!(
            "invalid original must prevent writing"
        )),
        Err("invalid")
    );
}
