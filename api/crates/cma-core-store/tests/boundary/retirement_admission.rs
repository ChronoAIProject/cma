use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use cma_core_store::operation_claims::folded_retirement::{
    completed_claim_document, FoldedClaim, FoldedClaimDecision, FoldedClaimOutcome,
};
use cma_core_store::sandbox_storage::event_records::event_document;
use cma_core_store::sandbox_storage::retirement_prefetch::RetirePrefetch;
use cma_core_store::sandbox_transactions::operator_recovery::OperatorRecoveryCalls;
use cma_core_store::sandbox_transactions::retirement_admission::rules::{
    claim_gate, moved_fence_is_written, replaced_predecessor, replay_answer, replay_hold,
    retained_change_refuses, seal_fence, stored_claim_answer, ClaimGate, ReplayAnswer, ReplayHold,
    SealFence,
};
use cma_core_store::sandbox_transactions::retirement_admission::{
    retiring_sandbox, AdmittedRetirement, PendingRetirement, RetirementAdmissionCalls,
};
use cma_core_store::sandbox_transactions::retirement_seal::{
    RetireAdmission, RetireRequest, RetirementOutcome, RetirementParent, RetirementReceipt,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use layer2_core::OperationClaim;
use mongodb::{
    bson::{doc, serialize_to_document, Bson, Document},
    Client,
};

use super::home_dispatch::unbound_home;
use super::operator_recovery;
use super::retained_decisions::sandbox;
use super::scripted_server::{found, matched, server, Commands};

const AT: &str = "2027-01-01T00:00:00Z";
const NOW: i64 = 1_790_000_000_000;

type Loaded = (RetirementParent, RetirePrefetch);

/// Holds the rows of the first read and notes each step beside the commands of the server.
struct Owner {
    commands: Commands,
    loaded: Mutex<Option<Loaded>>,
}

impl Owner {
    fn step(&self, name: String) {
        self.commands.lock().unwrap().push(doc! { "step": name });
    }
}

const CALLS: RetirementAdmissionCalls<Owner> = RetirementAdmissionCalls {
    load: |owner, _, request, _| {
        Box::pin(async move {
            assert_eq!(request.sandbox_id, &sandbox().id);
            Ok(owner.loaded.lock().unwrap().take())
        })
    },
    admit: |request, status, previous| {
        if matches!(status, SandboxStatus::Retiring | SandboxStatus::Retired) {
            return Ok(RetireAdmission::Replay);
        }
        Ok(RetireAdmission::Seal(retirement(request.op_id, previous)))
    },
    sealed_receipt: |parent, _, lease| {
        assert!(parent.row.contains_key("retirement_seal"));
        Ok(receipt(lease.op_fence))
    },
    pass_older_debts: |owner, _, _, mut lease, (has_lease, debts)| {
        Box::pin(async move {
            owner.step(format!("pass {} debts, {has_lease}", debts.len()));
            lease.op_fence += debts.len() as u64;
            Ok(lease)
        })
    },
    preceding: |parent, lease| {
        let pause = doc! { "status": parent.status.as_str(), "fence": lease.op_fence as i64 };
        (Some(Ok(pause)), None)
    },
    time: |now| {
        assert_eq!(now, NOW);
        Ok(AT.into())
    },
    recovery: OperatorRecoveryCalls {
        admitted_lease: |request, _, previous| Some(retirement(request.op_id, previous)),
        slot_release_origin: |_, receipt| Ok(doc! { "op_id": &receipt.op_id }),
        unbound_home: |row, _| Ok(row.contains_key("adopted_home").then(unbound_home)),
    },
};

fn lease(kind: MajorOpKind, op_id: &str, previous: Option<&ActiveOpLease>) -> ActiveOpLease {
    ActiveOpLease::successor(previous, op_id.into(), kind, "member-a".into(), NOW).unwrap()
}

fn retirement(op_id: &str, previous: Option<&ActiveOpLease>) -> ActiveOpLease {
    lease(MajorOpKind::RetireSandbox, op_id, previous)
}

fn receipt(op_fence: u64) -> RetirementReceipt {
    let sandbox = sandbox();
    RetirementReceipt {
        sandbox_id: sandbox.id,
        owner: sandbox.owner,
        op_id: "retire-a".into(),
        op_fence,
        accepted_at_ms: NOW,
    }
}

fn parent(status: SandboxStatus, lease: ActiveOpLease) -> RetirementParent {
    let mut aggregate = sandbox();
    aggregate.status = status;
    // The shared fixture is retired and names a delivered credential that it does not have.
    aggregate.credential.delivered = false;
    if status != SandboxStatus::Retired {
        aggregate.retired_at = None;
    }
    aggregate.hydrate_operation_lease(Some(lease.clone()));
    RetirementParent {
        status,
        revision: 6,
        row: doc! {
            "_id": aggregate.id.as_str(),
            "status": status.as_str(),
            "last_seq": 4_i32,
            "retirement_seal": {},
            "retirement_preemption": { "kept": true },
            "op_lease": serialize_to_document(&lease).unwrap(),
        },
        lease: Some(lease),
        aggregate,
    }
}

/// A paused Sandbox. Its last operation has the second fence.
fn paused() -> RetirementParent {
    let first = lease(MajorOpKind::ProvisionSandbox, "create-a", None);
    parent(
        SandboxStatus::Paused,
        lease(MajorOpKind::PauseSandbox, "pause-a", Some(&first)),
    )
}

/// A Sandbox that this request has retired before, at the first fence.
fn retired_before(status: SandboxStatus) -> RetirementParent {
    parent(status, retirement("retire-a", None))
}

fn read_ahead(older_debts: usize) -> RetirePrefetch {
    RetirePrefetch {
        operation_claim: None,
        account_erasing: false,
        pool_claim_guards_to_activate: vec![],
        outbox_debts: vec![doc! {}; older_debts],
        issuance: None,
        credentials: vec![],
        revocations: vec![],
        agents: vec![],
        legacy_log_tails: None,
        command_settlement: None,
        segmented: None,
        worktrees: vec![],
        workspaces: vec![],
        bindings: vec![],
        sandbox_usage: None,
    }
}

struct Fixture {
    client: Client,
    store: CoreStore,
    owner: Owner,
}

/// Whether this command works on this collection.
fn names(name: &str, command: &Document, collection: &str) -> bool {
    command.get_str(name).is_ok_and(|named| named == collection)
}

/// The stored row has this fence, and each write of a Sandbox finds this many rows.
async fn fixture(loaded: Loaded, fence: i64, written: i32) -> Fixture {
    let (client, commands) = server(move |name, command| match name {
        "find" if names(name, command, "sandbox_events") => {
            let event = SandboxEvent {
                sandbox_id: sandbox().id,
                seq: 4,
                appended_at: operator_recovery::AT.into(),
                kind: SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Paused,
                    to: SandboxStatus::Retiring,
                },
            };
            found([event_document(&event).unwrap()])
        }
        "find" => found([doc! { "_id": "row", "op_lease": { "op_fence": fence } }]),
        "update" if names(name, command, "sandboxes") => matched(written),
        "update" | "insert" => matched(1),
        _ => doc! { "ok": 1 },
    })
    .await;
    Fixture {
        store: CoreStore::new(client.database("retirement_admission_fixture")),
        client,
        owner: Owner {
            commands,
            loaded: Mutex::new(Some(loaded)),
        },
    }
}

fn claim() -> OperationClaim {
    OperationClaim::new(
        sandbox().owner,
        "retire",
        "key",
        [1; 32],
        SystemTime::now(),
        Duration::from_secs(60),
    )
}

impl Fixture {
    /// Admit the retirement in a transaction, with or without an operation claim.
    async fn admit(&self, keep: bool, claimed: bool) -> Result<AdmittedRetirement, ApplyError> {
        let sandbox = sandbox();
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "retire-a",
            member: "member-a",
            now_ms: NOW,
        };
        let claim = claim();
        let folded = FoldedClaim {
            claim: &claim,
            encode_outcome: &|sandbox| Ok(sandbox.status.as_str().into()),
        };
        let folded = claimed.then_some(&folded);
        let mut session = self.client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let admitting: BoxFuture<'_, _> = Box::pin(self.store.admit_retirement(
            &self.owner,
            &mut session,
            &request,
            keep,
            folded,
            &CALLS,
        ));
        admitting.await
    }

    /// Every step, read and write in the order in which they happened.
    fn traffic(&self) -> Vec<String> {
        let commands = self.owner.commands.lock().unwrap();
        let steps = commands.iter().filter_map(|command| {
            let (name, value) = command.iter().next().unwrap();
            match name.as_str() {
                "step" => Some(value.as_str().unwrap().to_owned()),
                "find" | "insert" | "update" => Some(format!("{name} {}", value.as_str().unwrap())),
                _ => None,
            }
        });
        steps.collect()
    }

    /// The only update of this collection.
    fn update(&self, collection: &str) -> Document {
        let commands = self.owner.commands.lock().unwrap();
        let sent = commands
            .iter()
            .find(|command| names("update", command, collection));
        let updates = sent.unwrap().get_array("updates").unwrap();
        assert_eq!(updates.len(), 1);
        updates[0].as_document().unwrap().clone()
    }
}

fn pending(admitted: Result<AdmittedRetirement, ApplyError>) -> PendingRetirement {
    match admitted {
        Ok(AdmittedRetirement::Pending(pending)) => *pending,
        Ok(_) => panic!("the retirement was answered"),
        Err(error) => panic!("the retirement was refused: {error:?}"),
    }
}

fn refusal(admitted: Result<AdmittedRetirement, ApplyError>) -> SandboxStoreError {
    match admitted {
        Err(ApplyError::Domain(refusal)) => refusal,
        Err(error) => panic!("another error: {error:?}"),
        Ok(_) => panic!("the retirement was admitted"),
    }
}

fn answered(
    admitted: Result<AdmittedRetirement, ApplyError>,
) -> FoldedClaimOutcome<RetirementOutcome> {
    match admitted {
        Ok(AdmittedRetirement::Answered(outcome)) => outcome,
        Ok(_) => panic!("the claim was not answered"),
        Err(error) => panic!("the claim was refused: {error:?}"),
    }
}

/// Nothing is written before the seal. The parent write carries every change of the admission.
#[tokio::test]
async fn a_new_retirement_waits_for_its_seal() {
    let before = paused();
    let row = before.row.clone();
    let fixture = fixture((before, read_ahead(0)), 2, 1).await;
    let pending = pending(fixture.admit(true, true).await);
    assert_eq!(fixture.traffic(), ["pass 0 debts, true"]);
    assert_eq!(pending.previous, row);
    assert_eq!(pending.previous_status, SandboxStatus::Paused);
    assert_eq!(pending.receipt, receipt(3));
    assert_eq!(pending.now, AT);
    let pause = pending.preceding_pause.unwrap().unwrap();
    assert_eq!(pause, doc! { "status": "paused", "fence": 3_i64 });
    assert!(pending.preceding_replacement.is_none());

    let mut held = serialize_to_document(&retirement("retire-a", None)).unwrap();
    held.insert("op_fence", 3_i64);
    let waiting = pending.retiring_parent.unwrap();
    assert_eq!(
        waiting,
        doc! {
            "_id": sandbox().id.as_str(),
            "owner": sandbox().owner.as_str(),
            "status": "retiring",
            "owner_slot_released": true,
            "op_lease": held.clone(),
            "retirement_preemption": { "kept": true },
        }
    );

    let write = pending.deferred_parent.unwrap();
    assert_eq!((write.current_fence, write.previous_seq), (Some(2), 4));
    assert_eq!(write.previous_status, SandboxStatus::Paused);
    assert_eq!(write.admission_guard, doc! {});
    let fields = &write.set_fields;
    assert_eq!(fields.get_document("op_lease").unwrap(), &held);
    assert_eq!(fields.get_str("status").unwrap(), "retiring");
    assert_eq!(fields.get_i64("revision").unwrap(), 7);
    assert!(fields.get_bool("owner_slot_released").unwrap());
    assert!(!fields.get_bool("work_pending").unwrap());
    assert_eq!(fields.get_str("work_ready_at").unwrap(), AT);
    assert_eq!(fields.get("work_lease_expires_at"), Some(&Bson::Null));
    assert_eq!(
        fields.get_document("owner_slot_release_origin").unwrap(),
        &doc! { "op_id": "retire-a" }
    );
    let replaced = |name: &String| name.starts_with("retirement_preemption.");
    assert!(!fields.keys().any(replaced));
    assert_eq!(write.unset_fields.len(), 11);
    assert!(write.unset_fields.contains_key("record.failure"));
    assert_eq!(write.retiring_sandbox.status, SandboxStatus::Retiring);
    assert_eq!(write.retiring_sandbox.revision, sandbox().revision + 1);
}

/// Two older debts have taken the fences 3 and 4.
#[tokio::test]
async fn a_moved_fence_is_written_before_the_children() {
    let written = fixture((paused(), read_ahead(2)), 4, 1).await;
    let pending = pending(written.admit(true, false).await);
    let steps = [
        "pass 2 debts, true",
        "update sandbox_admissions",
        "update sandboxes",
    ];
    assert_eq!(written.traffic(), steps);
    assert!(pending.retiring_parent.is_none() && pending.deferred_parent.is_none());
    assert_eq!(pending.receipt, receipt(5));

    let owner = written.update("sandbox_admissions");
    let id = doc! { "_id": sandbox().owner.as_str() };
    assert_eq!(owner.get_document("q").unwrap(), &id);
    assert!(owner.get_bool("upsert").unwrap());
    let raised = owner.get_document("u").unwrap();
    let step = raised.get_document("$inc").unwrap();
    assert_eq!(step, &doc! { "fence": 1_i64 });

    let write = written.update("sandboxes");
    let guard = write.get_document("q").unwrap();
    assert_eq!(guard.get_str("_id").unwrap(), sandbox().id.as_str());
    assert_eq!(guard.get_i64("op_lease.op_fence").unwrap(), 4);
    let change = write.get_document("u").unwrap();
    assert_eq!(change.get_document("$unset").unwrap().len(), 11);
    let fields = change.get_document("$set").unwrap();
    let held = fields.get_document("op_lease").unwrap();
    assert_eq!(held.get_i64("op_fence").unwrap(), 5);
    let replaced = |name: &str| fields.get(format!("retirement_preemption.{name}")).cloned();
    assert_eq!(replaced("predecessor_op_id"), Some("pause-a".into()));
    assert_eq!(replaced("predecessor_write_fence"), Some(2_i64.into()));
    assert_eq!(replaced("retire_op_id"), Some("retire-a".into()));
    assert_eq!(replaced("retire_fence"), Some(5_i64.into()));

    // Another writer has moved the row. Nothing follows.
    let moved = fixture((paused(), read_ahead(2)), 9, 0).await;
    let refused = refusal(moved.admit(true, false).await);
    assert_eq!(refused, SandboxStoreError::Conflict);
}

#[tokio::test]
async fn a_claim_answers_before_the_admission() {
    // The account goes first, although the claim has its answer already.
    let stored = completed_claim_document(&claim(), b"stored".to_vec()).unwrap();
    let mut erasing = read_ahead(0);
    erasing.account_erasing = true;
    erasing.operation_claim = Some(stored.clone());
    let erased = fixture((paused(), erasing), 2, 1).await;
    let refused = refusal(erased.admit(true, true).await);
    assert_eq!(refused, SandboxStoreError::AccountDeletionInProgress);

    let answer = async |row: Document| {
        let mut read = read_ahead(0);
        read.operation_claim = Some(row);
        let fixture = fixture((paused(), read), 2, 1).await;
        let outcome = answered(fixture.admit(true, true).await);
        assert_eq!(fixture.traffic(), Vec::<String>::new());
        outcome
    };
    let replayed = answer(stored.clone()).await;
    assert!(matches!(replayed, FoldedClaimOutcome::Replayed(bytes) if bytes == b"stored"));
    let unreadable = answer(doc! {}).await;
    assert!(matches!(unreadable, FoldedClaimOutcome::Fallback));

    // Without a claim neither row is asked.
    let mut read = read_ahead(0);
    read.account_erasing = true;
    read.operation_claim = Some(stored);
    let unclaimed = fixture((paused(), read), 2, 1).await;
    pending(unclaimed.admit(true, false).await);
}

#[tokio::test]
async fn a_repeated_request_is_answered_by_the_status() {
    let sealed = || retired_before(SandboxStatus::Retiring);
    let accepted = fixture((sealed(), read_ahead(0)), 1, 1).await;
    let Ok(AdmittedRetirement::Replayed { outcome, sandbox }) = accepted.admit(true, false).await
    else {
        panic!("the retirement was not replayed");
    };
    assert_eq!(outcome, RetirementOutcome::Replayed(receipt(1)));
    assert_eq!(sandbox.status, SandboxStatus::Retiring);
    assert_eq!(accepted.traffic(), ["find sandboxes"]);

    // The answer of a claim is stored after the owner's row is locked.
    let mut ended = retired_before(SandboxStatus::Retired);
    ended.aggregate.purge_after = Some(AT.into());
    let ended = fixture((ended, read_ahead(0)), 1, 1).await;
    let outcome = answered(ended.admit(true, true).await);
    let retired = RetirementOutcome::Retired {
        receipt: receipt(1),
        purge_after: AT.into(),
    };
    assert!(matches!(
        outcome,
        FoldedClaimOutcome::Committed { outcome, encoded }
            if outcome == retired && encoded == b"retired"
    ));
    let steps = [
        "find sandboxes",
        "update sandbox_admissions",
        "insert operation_claims",
    ];
    assert_eq!(ended.traffic(), steps);

    let mut undated = retired_before(SandboxStatus::Retired);
    undated.aggregate.purge_after = None;
    let undated = fixture((undated, read_ahead(0)), 1, 1).await;
    let refused = refusal(undated.admit(true, false).await);
    let missing = "retirement deadline is missing".to_owned();
    assert_eq!(refused, SandboxStoreError::Corrupt(missing));
}

#[tokio::test]
async fn a_request_that_lost_its_fence_is_not_answered() {
    let sealed = retired_before(SandboxStatus::Retiring);
    let newer = fixture((sealed, read_ahead(0)), 2, 1).await;
    let refused = refusal(newer.admit(true, true).await);
    assert_eq!(refused, SandboxStoreError::Conflict);
    assert_eq!(newer.traffic(), ["find sandboxes"]);

    // The lease belongs to another operation. Its fence is not read.
    let other = lease(MajorOpKind::PauseSandbox, "pause-a", None);
    let other = parent(SandboxStatus::Retiring, other);
    let other = fixture((other, read_ahead(0)), 1, 1).await;
    let refused = refusal(other.admit(true, true).await);
    assert_eq!(refused, SandboxStoreError::Conflict);
    assert_eq!(other.traffic(), Vec::<String>::new());

    let mut free = retired_before(SandboxStatus::Retiring);
    free.lease = None;
    let free = fixture((free, read_ahead(0)), 1, 1).await;
    let refused = refusal(free.admit(true, true).await);
    let missing = "retirement lease is missing".to_owned();
    assert_eq!(refused, SandboxStoreError::Corrupt(missing));
}

/// An operator admitted this retirement in the old way, without a seal.
#[tokio::test]
async fn an_older_admission_is_completed_first() {
    let older = fixture((operator_recovery::retiring(), read_ahead(0)), 1, 1).await;
    let pending = pending(older.admit(true, true).await);
    assert_eq!(older.traffic(), ["find sandboxes", "find sandbox_events"]);
    assert_eq!(pending.previous_status, SandboxStatus::Retiring);
    assert!(pending.retiring_parent.is_some() && pending.deferred_parent.is_some());
    assert!(pending.preceding_pause.is_none() && pending.preceding_replacement.is_none());
    assert_eq!((pending.receipt.op_fence, pending.now.as_str()), (1, AT));

    let mut unproved = retired_before(SandboxStatus::Retiring);
    unproved.row.remove("retirement_seal");
    let unproved = fixture((unproved, read_ahead(0)), 1, 1).await;
    let refused = refusal(unproved.admit(true, true).await);
    assert!(matches!(refused, SandboxStoreError::Corrupt(_)));
    assert_eq!(unproved.traffic(), ["find sandboxes"]);
}

#[tokio::test]
async fn an_unbound_home_stays_with_the_retired_sandbox() {
    let mut adopted = paused();
    adopted.row.insert("adopted_home", true);
    let adopted = fixture((adopted, read_ahead(2)), 4, 1).await;
    pending(adopted.admit(true, false).await);
    let write = adopted.update("sandboxes");
    let fields = write.get_document("u").unwrap().get_document("$set");
    let home = fields.unwrap().get_document("record.lifecycle.home");
    let expected = serialize_to_document(&unbound_home()).unwrap();
    assert_eq!(home.unwrap(), &expected);
}

#[tokio::test]
async fn a_revision_at_its_end_is_never_retired() {
    let last = |keep| async move {
        let mut parent = paused();
        parent.aggregate.revision = u64::MAX;
        let fixture = fixture((parent, read_ahead(0)), 2, 1).await;
        (refusal(fixture.admit(keep, false).await), fixture.traffic())
    };
    let kept = SandboxStoreError::InvalidTransaction("sandbox cannot transition to retirement");
    assert_eq!(last(true).await, (kept, vec![]));
    let (refused, steps) = last(false).await;
    let overflow = "retirement revision overflow".to_owned();
    assert_eq!(refused, SandboxStoreError::Corrupt(overflow));
    assert_eq!(steps, ["pass 0 debts, true"]);
}

#[test]
fn a_retiring_sandbox_has_no_unfinished_operation() {
    let mut before = paused().aggregate;
    before.work.attempts = 3;
    let held = retirement("retire-a", None);
    let retiring: Sandbox = retiring_sandbox(before.clone(), held.clone(), AT).unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(retiring.revision, before.revision + 1);
    assert_eq!(
        (retiring.updated_at.as_str(), retiring.work.attempts),
        (AT, 0)
    );
    assert!(retiring.lifecycle.owner_slot_released);
    assert_eq!(retiring.operation_lease(), Some(&held));
}

#[test]
fn a_claim_is_asked_before_the_admission() {
    let gate = |claim, erasing, stored| claim_gate::<&str, i32>(claim, erasing, stored);
    assert_eq!(gate(Some("claim"), true, Some(1)), ClaimGate::Erasing);
    assert_eq!(gate(Some("claim"), true, None), ClaimGate::Erasing);
    let stored = ClaimGate::Stored("claim", 1);
    assert_eq!(gate(Some("claim"), false, Some(1)), stored);
    assert_eq!(gate(Some("claim"), false, None), ClaimGate::Open);
    assert_eq!(gate(None, true, Some(1)), ClaimGate::Open);
}

#[test]
fn a_stored_claim_keeps_its_answer() {
    let replayed = stored_claim_answer::<()>(FoldedClaimDecision::Replay(vec![7]));
    assert!(matches!(replayed, FoldedClaimOutcome::Replayed(bytes) if bytes == [7]));
    let other = stored_claim_answer::<()>(FoldedClaimDecision::FingerprintMismatch);
    assert!(matches!(other, FoldedClaimOutcome::FingerprintMismatch));
    let fallback = stored_claim_answer::<()>(FoldedClaimDecision::Fallback);
    assert!(matches!(fallback, FoldedClaimOutcome::Fallback));
}

#[test]
fn an_admitted_change_keeps_its_sandbox() {
    assert!(retained_change_refuses(true, 4, Some("change")));
    assert!(retained_change_refuses::<&str>(true, u64::MAX, None));
    assert!(!retained_change_refuses::<&str>(true, 4, None));
    assert!(!retained_change_refuses(false, u64::MAX, Some("change")));
}

#[test]
fn only_a_retirement_under_its_fence_is_replayed() {
    let hold = |fence| replay_hold(MajorOpKind::RetireSandbox, fence);
    assert_eq!(hold(None), ReplayHold::CheckFence);
    assert_eq!(hold(Some(FenceCheck::Current)), ReplayHold::Held);
    assert_eq!(hold(Some(FenceCheck::StaleFence)), ReplayHold::Conflict);
    assert_eq!(hold(Some(FenceCheck::Superseded)), ReplayHold::Conflict);
    for fence in [None, Some(FenceCheck::Current)] {
        let other = replay_hold(MajorOpKind::PauseSandbox, fence);
        assert_eq!(other, ReplayHold::Conflict);
    }
}

#[test]
fn the_status_names_the_answer() {
    use SandboxStatus::{Retired, Retiring};
    let unsealed = replay_answer(Retiring, false);
    assert_eq!(unsealed, ReplayAnswer::CompleteAdmission);
    assert_eq!(replay_answer(Retiring, true), ReplayAnswer::Accepted);
    assert_eq!(replay_answer(Retired, true), ReplayAnswer::Retired);
    assert_eq!(replay_answer(Retired, false), ReplayAnswer::Retired);
}

#[test]
fn only_a_moved_fence_names_the_replaced_lease() {
    assert_eq!(replaced_predecessor(Some("lease"), 3, 3), None);
    assert_eq!(replaced_predecessor(Some("lease"), 3, 4), Some("lease"));
    assert_eq!(replaced_predecessor::<&str>(None, 3, 4), None);
}

#[test]
fn an_unmoved_fence_waits_for_the_seal() {
    let next = SealFence::WithSeal { stored: Some(2) };
    assert_eq!(seal_fence(3, 3, Some(2)), next);
    let first = SealFence::WithSeal { stored: None };
    assert_eq!(seal_fence(1, 1, None), first);
    assert_eq!(seal_fence(3, 3, Some(4)), SealFence::Conflict);
    assert_eq!(seal_fence(3, 3, None), SealFence::Conflict);
    assert_eq!(seal_fence(3, 3, Some(u64::MAX)), SealFence::Overflow);
    let moved = SealFence::BeforeChildren { stored: Some(4) };
    assert_eq!(seal_fence(3, 5, Some(2)), moved);
    let zero = SealFence::BeforeChildren { stored: None };
    assert_eq!(seal_fence(3, 0, Some(2)), zero);
}

#[test]
fn a_parent_is_written_at_its_own_fence() {
    let written = |fence| moved_fence_is_written(PreemptionOutcome::Applied { fence }, 5);
    assert!(written(5) && !written(4) && !written(6));
    assert!(!moved_fence_is_written(PreemptionOutcome::StaleFence, 5));
    assert!(!moved_fence_is_written(PreemptionOutcome::Superseded, 5));
}

#[test]
fn a_fence_outside_the_stored_range_keeps_the_standard_refusal() {
    use cma_core_store::sandbox_transactions::retirement_admission::signed;

    assert_eq!(signed(i64::MAX as u64).unwrap(), i64::MAX);
    let standard = i64::try_from(u64::MAX).unwrap_err().to_string();
    for fence in [i64::MAX as u64 + 1, u64::MAX] {
        assert!(matches!(
            signed(fence),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) if text == standard
        ));
    }
}
