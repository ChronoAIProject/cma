use std::sync::{Arc, Mutex};

use cma_core_store::operation_claims::folded_retirement::FoldedClaimOutcome;
use cma_core_store::sandbox_transactions::{
    retirement_attempts::AttemptFuture,
    retirement_entry::{
        attempt_error, attempts_end, confirm_claimed, retire_sandbox, retire_sandbox_with_claim,
        rules::{
            claim_confirmation, claimed_admission, claimed_retirement, ordinary_admission,
            retirement_account, retirement_source, wakes_cleanup, AttemptError, ClaimConfirmation,
            ClaimedAnswer, ClaimedEnd, RetirementAccount, RetirementSource, SealKind,
        },
        seal_kind, FoldedRetirement, ReadbackFuture, SandboxRetirement,
    },
    retirement_seal::{RetireRequest, RetirementOutcome, RetirementReceipt},
    ApplyError,
};
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::budget::BudgetError;
use layer2_core::sandbox::store::{
    operator_retirement_operation_id, DirectRetireWithClaim, SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus};
use layer2_core::{DeterministicKeyTree, SandboxId, SubjectId};
use mongodb::ClientSession;

use super::legacy_receipts::sandbox;
use super::scripted_server::{accepted, server};

const NOW: &str = "2026-01-01T00:00:00Z";
const NOW_MS: i64 = 1_767_225_600_000;

/// Records what the entry asks for, and answers as the test says.
#[derive(Clone)]
struct Application {
    core: CoreStore,
    manager: Option<&'static str>,
    erasing: Option<bool>,
    claim_stored: Result<bool, SandboxStoreError>,
    seal: fn() -> Result<RetirementOutcome, SandboxStoreError>,
    claimed: fn() -> Result<FoldedRetirement, SandboxStoreError>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Application {
    async fn new() -> Self {
        let (client, _) = server(|_, _| accepted()).await;
        Self {
            core: CoreStore::new(client.database("retirement_entry_fixture")),
            manager: Some("manager-1"),
            erasing: Some(false),
            claim_stored: Ok(true),
            seal: || Ok(RetirementOutcome::Sealed(receipt())),
            claimed: || Ok(FoldedClaimOutcome::Fallback),
            seen: Arc::default(),
        }
    }

    fn note(&self, text: String) {
        self.seen.lock().unwrap().push(text);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }
}

/// The driver sends nothing for a transaction without an operation, so its commit is always known.
#[allow(clippy::disallowed_methods)]
async fn start(session: &mut ClientSession) {
    session.start_transaction().await.unwrap();
}

impl Application {
    fn seal<'a>(
        self,
        session: &'a mut ClientSession,
        request: &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, (RetirementOutcome, Sandbox)> {
        Box::pin(async move {
            start(session).await;
            assert_eq!((request.member, request.now_ms), ("manager-1", NOW_MS));
            assert_eq!(request.owner.as_str(), "owner");
            self.note(format!("seal {}", request.op_id));
            let outcome = (self.seal)().map_err(ApplyError::Domain)?;
            Ok((outcome, sandbox(request.sandbox_id.as_str())))
        })
    }

    fn seal_with_claim<'a>(
        self,
        session: &'a mut ClientSession,
        request: &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, FoldedRetirement> {
        Box::pin(async move {
            start(session).await;
            assert_eq!((request.member, request.now_ms), ("manager-1", NOW_MS));
            assert_eq!(request.owner.as_str(), "owner");
            assert_eq!(request.sandbox_id.as_str(), "sbx_own");
            assert_eq!(request.op_id, owner_key("sbx_own"));
            self.note("seal with claim".into());
            Ok((self.claimed)().map_err(ApplyError::Domain)?)
        })
    }

    fn read_claim(&self) -> ReadbackFuture<bool> {
        self.note("read claim".into());
        let stored = self.claim_stored.clone();
        Box::pin(async { stored })
    }

    /// Notes the read when it runs, not when it is handed over.
    async fn read_account(&self) -> Option<bool> {
        self.note("account".into());
        self.erasing
    }
}

fn receipt() -> RetirementReceipt {
    RetirementReceipt {
        sandbox_id: SandboxId("sbx_own".into()),
        owner: SubjectId("owner".into()),
        op_id: "operation".into(),
        op_fence: 3,
        accepted_at_ms: NOW_MS,
    }
}

fn retired() -> RetirementOutcome {
    RetirementOutcome::Retired {
        receipt: receipt(),
        purge_after: NOW.into(),
    }
}

fn owner_key(sandbox: &str) -> String {
    DeterministicKeyTree::ingress_scope_key("owner", "retire_sandbox", sandbox)
}

async fn retire(
    app: &Application,
    at: &str,
    snapshot: Option<&Sandbox>,
) -> Result<Sandbox, SandboxStoreError> {
    let (owner, sandbox_id) = (SubjectId("owner".into()), SandboxId("sbx_own".into()));
    let retirement = SandboxRetirement {
        owner: &owner,
        sandbox_id: &sandbox_id,
        requested_at: at,
        manager: app.manager,
    };
    let wake = |id: &SandboxId, outcome: &RetirementOutcome| {
        assert_eq!(outcome.receipt(), &receipt());
        app.note(format!("wake {}", id.as_str()));
    };
    retire_sandbox(
        &app.core,
        retirement,
        snapshot,
        |session, request| app.clone().seal(session, request),
        |_| panic!("a known commit needs no confirmation"),
        wake,
    )
    .await
}

async fn retire_claimed(
    app: &Application,
    at: &str,
) -> Result<DirectRetireWithClaim, SandboxStoreError> {
    let (owner, sandbox_id) = (SubjectId("owner".into()), SandboxId("sbx_own".into()));
    let retirement = SandboxRetirement {
        owner: &owner,
        sandbox_id: &sandbox_id,
        requested_at: at,
        manager: app.manager,
    };
    retire_sandbox_with_claim(
        &app.core,
        retirement,
        |session, request| app.clone().seal_with_claim(session, request),
        || app.read_claim(),
        app.read_account(),
        |id, _| app.note(format!("wake {}", id.as_str())),
    )
    .await
}

/// The application calls the entry in boxed futures that move between threads. This does not
/// compile when the entry loses that proof, for example through a generic async closure.
#[test]
fn a_retirement_with_a_claim_can_move_between_threads() {
    type Encoder = dyn Fn(&Sandbox) -> Result<Vec<u8>, SandboxStoreError> + Send + Sync;
    fn retired<'a>(
        core: &'a CoreStore,
        retirement: SandboxRetirement<'a>,
        encode: Arc<Encoder>,
    ) -> BoxFuture<'a, Result<DirectRetireWithClaim, SandboxStoreError>> {
        Box::pin(async move {
            retire_sandbox_with_claim(
                core,
                retirement,
                move |session, _| {
                    let encode = encode.clone();
                    Box::pin(async move {
                        start(session).await;
                        let encoded = encode(&sandbox("sbx_own")).map_err(ApplyError::Domain)?;
                        Ok(FoldedClaimOutcome::Replayed(encoded))
                    })
                },
                || Box::pin(async { Ok(true) }),
                async { Some(false) },
                |_, _| (),
            )
            .await
        })
    }
    let _ = retired;
}

#[tokio::test]
async fn an_operator_retires_only_the_sandbox_of_its_snapshot() {
    use RetirementSource::{Conflict, Operator, Owner};
    for (snapshot, source) in [
        (None, Owner),
        (Some(("owner", "sbx_own")), Operator),
        (Some(("other", "sbx_own")), Conflict),
        (Some(("owner", "sbx_other")), Conflict),
        (Some(("sbx_own", "owner")), Conflict),
    ] {
        assert_eq!(retirement_source(snapshot, "owner", "sbx_own"), source);
    }

    let app = Application::new().await;
    retire(&app, NOW, None).await.unwrap();
    let own = format!("seal {}", owner_key("sbx_own"));
    assert_eq!(app.take(), [own, "wake sbx_own".into()]);

    let expected = sandbox("sbx_own");
    retire(&app, NOW, Some(&expected)).await.unwrap();
    let key = operator_retirement_operation_id(&expected);
    assert_ne!(key, owner_key("sbx_own"));
    assert_eq!(app.take()[0], format!("seal {key}"));

    let mut foreign = sandbox("sbx_own");
    foreign.owner = SubjectId("other".into());
    for snapshot in [foreign, sandbox("sbx_other")] {
        let refused = retire(&app, NOW, Some(&snapshot)).await;
        assert_eq!(refused.unwrap_err(), SandboxStoreError::Conflict);
        assert!(app.take().is_empty());
    }
}

#[tokio::test]
async fn a_seal_wakes_the_cleanup_only_while_there_is_one() {
    assert!(wakes_cleanup(SealKind::Sealed));
    assert!(wakes_cleanup(SealKind::Replayed));
    assert!(!wakes_cleanup(SealKind::Retired));
    // Each kind is checked by itself, because two of them wake alike.
    for (outcome, kind) in [
        (RetirementOutcome::Sealed(receipt()), SealKind::Sealed),
        (RetirementOutcome::Replayed(receipt()), SealKind::Replayed),
        (retired(), SealKind::Retired),
    ] {
        assert_eq!(seal_kind(&outcome), kind);
    }
    let mut app = Application::new().await;
    let seals: [(fn() -> _, usize); 3] = [
        (|| Ok(RetirementOutcome::Sealed(receipt())), 2),
        (|| Ok(RetirementOutcome::Replayed(receipt())), 2),
        (|| Ok(retired()), 1),
    ];
    for (seal, steps) in seals {
        app.seal = seal;
        let stored = retire(&app, NOW, None).await.unwrap();
        assert_eq!(stored.id.as_str(), "sbx_own");
        assert_eq!(app.take().len(), steps);
    }
    app.seal = || Err(SandboxStoreError::NotFound);
    let refused = retire(&app, NOW, None).await;
    assert_eq!(refused.unwrap_err(), SandboxStoreError::NotFound);
    assert_eq!(app.take().len(), 1);
}

#[tokio::test]
async fn an_invalid_time_or_a_missing_manager_seals_nothing() {
    let mut app = Application::new().await;
    let time = SandboxStoreError::InvalidTransaction("invalid retirement timestamp");
    for at in ["", "yesterday", "2026-01-01"] {
        assert_eq!(retire(&app, at, None).await.unwrap_err(), time);
        assert!(app.take().is_empty());
        assert_eq!(retire_claimed(&app, at).await, Err(time.clone()));
        assert_eq!(app.take(), ["account"]);
    }
    app.manager = None;
    let manager = SandboxStoreError::InvalidTransaction("owner retirement has no manager identity");
    assert_eq!(retire(&app, NOW, None).await.unwrap_err(), manager);
    assert!(app.take().is_empty());
    let answer = retire_claimed(&app, NOW).await;
    assert_eq!(answer, Ok(DirectRetireWithClaim::Fallback));
    assert_eq!(app.take(), ["account"]);

    // Without both, each path reports the time. Both come before the snapshot.
    assert_eq!(retire(&app, "yesterday", None).await.unwrap_err(), time);
    assert!(app.take().is_empty());
    assert_eq!(retire_claimed(&app, "yesterday").await, Err(time.clone()));
    assert_eq!(app.take(), ["account"]);
    let foreign = sandbox("sbx_other");
    for (at, expected) in [("yesterday", time), (NOW, manager)] {
        let refused = retire(&app, at, Some(&foreign)).await;
        assert_eq!(refused.unwrap_err(), expected);
        assert!(app.take().is_empty());
    }

    let ordinary = |time, member| ordinary_admission(time, member, "no manager");
    let claimed = |time, member| claimed_admission::<u8, u8, &str>(time, member);
    assert_eq!(ordinary(Ok(5), Some("m")), Ok((5, "m")));
    assert_eq!(claimed(Ok(5), Some("m")), Ok((5, "m")));
    assert_eq!(ordinary(Ok(5), None), Err("no manager"));
    assert_eq!(claimed(Ok(5), None), Err(ClaimedEnd::NoManager));
    for member in [None, Some("m")] {
        assert_eq!(ordinary(Err("time"), member), Err("time"));
        let invalid = Err(ClaimedEnd::InvalidTime("time"));
        assert_eq!(claimed(Err("time"), member), invalid);
    }
}

#[tokio::test]
async fn a_claimed_retirement_checks_the_account_before_it_answers() {
    use DirectRetireWithClaim::{Completed, Fallback, FingerprintMismatch};
    assert_eq!(retirement_account(Some(false)), RetirementAccount::Open);
    assert_eq!(retirement_account(Some(true)), RetirementAccount::Erasing);
    assert_eq!(retirement_account(None), RetirementAccount::Unreadable);

    let committed: [fn() -> Result<FoldedRetirement, SandboxStoreError>; 2] = [
        || {
            let outcome = RetirementOutcome::Sealed(receipt());
            Ok(FoldedClaimOutcome::Committed {
                outcome,
                encoded: vec![7],
            })
        },
        || {
            let outcome = retired();
            Ok(FoldedClaimOutcome::Committed {
                outcome,
                encoded: vec![7],
            })
        },
    ];
    let mut app = Application::new().await;
    for (claimed, wakes) in committed.into_iter().zip([true, false]) {
        // A committed retirement answers also when the account could not be read.
        (app.claimed, app.erasing) = (claimed, None);
        assert_eq!(retire_claimed(&app, NOW).await, Ok(Completed(vec![7])));
        let mut steps = vec!["seal with claim"];
        steps.extend(wakes.then_some("wake sbx_own"));
        assert_eq!(app.take(), steps);
    }
    app.claimed = || Err(SandboxStoreError::AccountDeletionInProgress);
    let erased = retire_claimed(&app, NOW).await;
    assert_eq!(erased, Err(SandboxStoreError::AccountDeletionInProgress));
    assert_eq!(app.take(), ["seal with claim"]);

    let checked: [(fn() -> _, _); 5] = [
        (
            || Ok(FoldedClaimOutcome::Replayed(vec![9])),
            Ok(Completed(vec![9])),
        ),
        (
            || Ok(FoldedClaimOutcome::FingerprintMismatch),
            Ok(FingerprintMismatch),
        ),
        (|| Ok(FoldedClaimOutcome::Fallback), Ok(Fallback)),
        (|| Err(SandboxStoreError::NotFound), Ok(Fallback)),
        (
            || Err(SandboxStoreError::Duplicate),
            Err(SandboxStoreError::Duplicate),
        ),
    ];
    let unread = SandboxStoreError::Unavailable("account standing unavailable".into());
    for (claimed, answer) in checked {
        app.claimed = claimed;
        for (erasing, expected) in [
            (Some(false), answer),
            (
                Some(true),
                Err(SandboxStoreError::AccountDeletionInProgress),
            ),
            (None, Err(unread.clone())),
        ] {
            app.erasing = erasing;
            assert_eq!(retire_claimed(&app, NOW).await, expected);
            assert_eq!(app.take(), ["seal with claim", "account"]);
        }
    }
}

#[tokio::test]
async fn only_a_written_claim_is_read_back() {
    use ClaimConfirmation::{Keep, Read, Unconfirmed};
    for stored in [None, Some(false), Some(true)] {
        assert_eq!(claim_confirmation(false, stored), Keep);
    }
    assert_eq!(claim_confirmation(true, None), Read);
    assert_eq!(claim_confirmation(true, Some(true)), Keep);
    assert_eq!(claim_confirmation(true, Some(false)), Unconfirmed);

    let mut app = Application::new().await;
    let lost = SandboxStoreError::Unavailable("lost".into());
    for (stored, kept) in [
        (Ok(true), Ok(true)),
        (Ok(false), Ok(false)),
        (Err(lost.clone()), Err(lost)),
    ] {
        app.claim_stored = stored;
        let outcome = RetirementOutcome::Sealed(receipt());
        let written = FoldedClaimOutcome::Committed {
            outcome,
            encoded: vec![7],
        };
        let result = confirm_claimed(&|| app.read_claim(), written).await;
        assert_eq!(result.map(|result| result.is_some()), kept);
        assert_eq!(app.take(), ["read claim"]);
        for unwritten in [
            FoldedClaimOutcome::Replayed(vec![7]),
            FoldedClaimOutcome::FingerprintMismatch,
            FoldedClaimOutcome::Fallback,
        ] {
            let result = confirm_claimed(&|| app.read_claim(), unwritten).await;
            assert!(result.unwrap().is_some());
            assert!(app.take().is_empty());
        }
    }
}

#[test]
fn each_end_of_the_attempts_keeps_its_place() {
    let outcome = RetirementOutcome::Replayed(receipt());
    let committed = FoldedClaimOutcome::Committed {
        outcome: outcome.clone(),
        encoded: vec![7],
    };
    let erasing = SandboxStoreError::AccountDeletionInProgress;
    for (ended, end) in [
        (
            Ok(committed),
            ClaimedEnd::Committed {
                outcome,
                encoded: vec![7],
            },
        ),
        (
            Ok(FoldedClaimOutcome::Replayed(vec![9])),
            ClaimedEnd::Replayed(vec![9]),
        ),
        (
            Ok(FoldedClaimOutcome::FingerprintMismatch),
            ClaimedEnd::FingerprintMismatch,
        ),
        (Ok(FoldedClaimOutcome::Fallback), ClaimedEnd::Fallback),
        (Err(erasing.clone()), ClaimedEnd::Erasing(erasing)),
    ] {
        assert_eq!(attempts_end(ended), end);
    }

    // The answer of each end, with plain values.
    type End = ClaimedEnd<u8, u8, u8>;
    let step = |end: End| {
        let step = claimed_retirement(end);
        (step.check_account, step.committed, step.answer)
    };
    let committed = End::Committed {
        outcome: 1,
        encoded: 2,
    };
    assert_eq!(
        step(committed),
        (false, Some(1), ClaimedAnswer::Completed(2))
    );
    assert_eq!(
        step(End::Erasing(3)),
        (false, None, ClaimedAnswer::Error(3))
    );
    assert_eq!(
        step(End::InvalidTime(3)),
        (true, None, ClaimedAnswer::Error(3))
    );
    assert_eq!(step(End::Failed(3)), (true, None, ClaimedAnswer::Error(3)));
    assert_eq!(
        step(End::Replayed(2)),
        (true, None, ClaimedAnswer::Completed(2))
    );
    let mismatch = (true, None, ClaimedAnswer::FingerprintMismatch);
    assert_eq!(step(End::FingerprintMismatch), mismatch);
    for end in [End::NoManager, End::Fallback, End::Refused] {
        assert_eq!(step(end), (true, None, ClaimedAnswer::Fallback));
    }
}

/// All 36 store errors. Only four are left to the ordinary path.
#[test]
fn every_store_error_keeps_its_place() {
    use SandboxStoreError::*;
    let transition = "sandbox cannot transition to retirement";
    let busy = LifecycleBusy {
        status: SandboxStatus::Retired,
        reason: SandboxLifecycleBlocker::NotActive,
    };
    for (error, observed) in [
        (NotFound, AttemptError::NotFound),
        (Conflict, AttemptError::Conflict),
        (busy, AttemptError::LifecycleBusy),
        (
            InvalidTransaction(transition),
            AttemptError::InvalidTransaction(transition),
        ),
    ] {
        assert_eq!(attempt_error(&error), observed);
        assert_eq!(attempts_end(Err(error)), ClaimedEnd::Refused);
    }
    let erasing = AccountDeletionInProgress;
    assert_eq!(attempt_error(&erasing), AttemptError::AccountDeletion);
    assert_eq!(
        attempts_end(Err(erasing.clone())),
        ClaimedEnd::Erasing(erasing)
    );
    for text in [
        "",
        "another transition",
        "sandbox cannot transition to retirement ",
        "Sandbox cannot transition to retirement",
    ] {
        let near = InvalidTransaction(text);
        assert_eq!(attempt_error(&near), AttemptError::InvalidTransaction(text));
        assert_eq!(attempts_end(Err(near.clone())), ClaimedEnd::Failed(near));
    }
    let others = [
        Budget(BudgetError::OwnerExhausted),
        CreditRestricted,
        AdmissionPaused,
        SessionCapacityUnavailable,
        TransactionCleanupCapacityExhausted,
        Duplicate,
        AuthorityEnded,
        CheckpointInProgress,
        SequenceConflict,
        CaptureAdvanced,
        CommandOutputMismatch,
        AgentLogCapacityExceeded,
        LimitReached {
            limit: 1,
            live: 1,
            usage: SandboxQuotaUsage {
                active: 1,
                retiring_charged: 0,
                retiring_released: 0,
            },
        },
        GlobalCapacityReached,
        SandboxNotReady,
        RetainedRuntimeUnverified,
        WorkspaceRemovalSandboxPaused,
        WorkspaceNameConflict,
        WorkspaceLimitReached { limit: 1, live: 1 },
        WorkspaceHasLiveAgents,
        WorkspaceOriginConflict,
        WorkspaceRecoveryConflict,
        SandboxOriginConflict,
        WorkspaceNotReady,
        AgentLimitReached { limit: 1, live: 1 },
        FirstMessageAttributionInvalid,
        AgentCreationConflict,
        InvalidPage,
        Unavailable(transition.into()),
        AgentMessageUpdateUnpublished(transition.into()),
        Corrupt(transition.into()),
    ];
    assert_eq!(others.len() + 5, 36);
    for error in others {
        assert_eq!(attempt_error(&error), AttemptError::Other, "{error:?}");
        assert_eq!(attempts_end(Err(error.clone())), ClaimedEnd::Failed(error));
    }
}
