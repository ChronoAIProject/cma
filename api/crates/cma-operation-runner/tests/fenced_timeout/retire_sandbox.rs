use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::{
    retire_sandbox::{execute_retire_sandbox, RetireSandboxPort},
    retire_sandbox_rules::{retirement_progress, RetireSandboxTarget},
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Publication {
    Pending,
    Retired(u64),
    StaleFence,
    Superseded,
}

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
    published: Result<Publication, &'static str>,
    calls: Mutex<Vec<Call>>,
    seal_release: Option<Notify>,
}

#[test]
fn retirement_keeps_the_first_error_and_counts_only_terminal_rows() {
    let mut count = 0;
    let mut first_error = None;
    for (result, expected) in [
        (Ok(None), (0, None)),
        (Err("first"), (0, Some("first"))),
        (Ok(Some("original-deadline".into())), (1, Some("first"))),
        (Err("later"), (0, Some("first"))),
        (Ok(None), (0, Some("first"))),
    ] {
        let progress = retirement_progress(first_error, result);
        assert_eq!(progress, expected);
        count += progress.0;
        first_error = progress.1;
    }
    assert_eq!((count, first_error), (1, Some("first")));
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
    type Publication = Publication;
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
    ) -> Result<Publication, &'static str> {
        self.record("publish", target);
        self.published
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
            Ok(Publication::Retired(91)),
            Ok(Publication::Retired(91)),
            vec![call("seal"), call("publish")],
        ),
        (
            true,
            Err("seal unavailable"),
            Ok(Publication::Retired(91)),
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
            Ok(Publication::Pending),
            Ok(Publication::Pending),
            vec![call("publish")],
        ),
        (
            false,
            Err("already sealed"),
            Ok(Publication::StaleFence),
            Ok(Publication::StaleFence),
            vec![call("publish")],
        ),
        (
            false,
            Err("already sealed"),
            Ok(Publication::Superseded),
            Ok(Publication::Superseded),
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
        published: Ok(Publication::Retired(91)),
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
    assert_eq!(work.await, Ok(Publication::Retired(91)));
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
    use RetirementFinality::*;
    use RetirementFinalityAction::*;

    for (observed, action) in [
        (DebtsClosed(false), Pending),
        (DebtsClosed(true), ReadPoolCleanup),
        (PoolCleanupPending(true), Pending),
        (PoolCleanupPending(false), ReadArchive),
        (ArchivePending(true), Pending),
        (ArchivePending(false), WriteRetired),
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
