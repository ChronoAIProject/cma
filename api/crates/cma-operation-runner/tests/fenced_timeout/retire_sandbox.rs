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
        slot_released: Some(Some(true)),
        ..origin
    };
    assert_eq!(retirement_seal_action(exact), ReadExpectedDebts);
    for refused in [
        RetirementSealObservation {
            origin: Some(9),
            ..exact
        },
        RetirementSealObservation {
            slot_released: Some(None),
            ..exact
        },
        RetirementSealObservation {
            slot_released: Some(Some(false)),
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
