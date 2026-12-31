use super::{
    agent_log_legacy_proof::UnansweredStore,
    agent_startup_claim::operation,
    command_row_authority::command,
    scripted_server::{accepted, server},
};
use cma_core_store::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{
        startup_failure::{
            claim::{StartupCommandWitness, StartupCustody},
            projection::classification::ApplyError,
            worktree_refusal::{rules::*, FailedStartup, StartupRollbackProof},
        },
        transaction_scope::TransactionScope,
    },
    guarded::GuardedWriteError,
    startup_open::{StartupWorktreeRefusal, SKILL_FAILURE, WORKTREE_REFUSAL},
};
use cma_operation_runner::fenced_timeout::{
    OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget,
    RollbackCause, RollbackConfirmation,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_io::{AdmissionReceipt, CommandFailure, CommandFailureCode},
        store::{AgentStartupClaim, SandboxStoreError},
        Agent, AgentOrigin, FirstMessageDelivery, FirstMessageRecord, WorktreeStatus,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, Document},
    ClientSession,
};
use std::sync::Mutex;

const AT: &str = "2026-09-05T00:00:09Z";
const RESERVATION: &str = "startup_purge_reservation";

/// The evidence of the receiver that it purged the slot of this operation.
pub(super) fn purged(context: &OperationContext) -> StartupRollbackProof {
    let QuiescenceTarget::AgentSlot {
        runtime_id,
        boot_id,
        slot,
        authority_fence,
    } = &context.quiescence_target
    else {
        panic!("no Agent slot")
    };
    let evidence = QuiescenceEvidence::AgentSlot {
        authority: QuiescenceAuthority {
            action_key: context.quiescence_key().as_str().into(),
            runtime_generation: context.runtime_generation,
            owner_member: context.lease.owner_member.clone(),
            owner_epoch: context.owner_epoch,
        },
        runtime_id: runtime_id.clone(),
        boot_id: boot_id.clone(),
        slot: slot.clone(),
        authority_fence: authority_fence + 1,
        surviving_processes: 0,
    };
    StartupRollbackProof::Purged(QuiescenceProof::confirm(context, evidence).unwrap())
}

fn refusal(context: &OperationContext, observed_on_purge: bool) -> StartupWorktreeRefusal {
    let key = context
        .keys()
        .supervisor_operation_key("open_agent_complete");
    StartupWorktreeRefusal {
        effect_key: key.to_string(),
        request_sha256: "a".repeat(64),
        detail: "Retained checkout".into(),
        observed_on_purge,
    }
}

pub(super) fn refused(context: &OperationContext, observed_on_purge: bool) -> StartupRollbackProof {
    StartupRollbackProof::Worktree(refusal(context, observed_on_purge))
}

pub(super) fn failed<'a>(
    claim: &'a AgentStartupClaim,
    context: &'a OperationContext,
    proof: &'a StartupRollbackProof,
    cause: RollbackCause,
) -> FailedStartup<'a> {
    FailedStartup {
        rollback: StartupCustody {
            claim,
            context,
            scope_is_current: &|| true,
        },
        proof,
        cause,
        appended_at: AT.into(),
    }
}

fn corrupt(error: ApplyError) -> String {
    match error {
        ApplyError::Domain(SandboxStoreError::Corrupt(text)) => text,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_proof_answers_for_its_own_operation() {
    let (_, context) = operation();
    let mut other = context.clone();
    other.lease.op_id = "other".into();
    for proof in [purged(&context), refused(&context, false)] {
        assert!(proof.matches(&context));
        assert!(!proof.matches(&other));
    }
}

#[test]
fn a_proof_counts_only_for_its_reservation_and_cause() {
    use RollbackCause::{CreateCredentialExpiry, Deadline, EffectRefused};
    let (claim, context) = operation();
    let purge = purged(&context);
    let result = |proof: &StartupRollbackProof, cause, reservation: &Document| {
        failed(&claim, &context, proof, cause)
            .validate_proof(reservation)
            .map_err(corrupt)
    };
    let other = Err("Purge proof does not match reservation".to_owned());
    assert_eq!(
        result(&purge, Deadline, &doc! {"authority_fence": 2_i64}),
        Ok(())
    );
    for reservation in [
        doc! {"authority_fence": 1_i64},
        doc! {"authority_fence": 3_i64},
        doc! {"authority_fence": -2_i64},
        doc! {"authority_fence": 2_i32},
        doc! {},
    ] {
        assert_eq!(result(&purge, Deadline, &reservation), other);
    }
    let none = doc! {};
    let cause = Err("Agent checkout refusal requires EffectRefused rollback".to_owned());
    let at_open = refused(&context, false);
    assert_eq!(result(&at_open, EffectRefused, &none), Ok(()));
    assert_eq!(result(&at_open, Deadline, &none), cause);
    assert_eq!(result(&at_open, CreateCredentialExpiry, &none), cause);
    assert_eq!(result(&refused(&context, true), Deadline, &none), Ok(()));

    // Evidence of another kind never belongs to an Agent slot.
    assert_eq!(
        proof_refusal(EndedReceiver::Purged { fence: None }, None, Deadline),
        Some(ProofRefusal::NotAnAgentSlot)
    );
    // A fence that BSON cannot store equals only an absent one.
    let large = EndedReceiver::Purged {
        fence: Some(u64::MAX),
    };
    assert_eq!(proof_refusal(large, None, Deadline), None);
    assert_eq!(
        proof_refusal(large, Some(-1), Deadline),
        Some(ProofRefusal::OtherReservation)
    );
}

#[test]
fn a_receiver_is_bound_only_by_its_own_evidence() {
    let (claim, context) = operation();
    let reservation = doc! {"authority_fence": 2_i64};
    let bind = |proof: &StartupRollbackProof, row: &Document| {
        let (mut reservation, mut filter) = (reservation.clone(), doc! {});
        let bound = failed(&claim, &context, proof, RollbackCause::EffectRefused)
            .bind_terminal_proof(row, &mut reservation, &mut filter)
            .unwrap();
        (bound, reservation, filter)
    };
    let marker = |on_purge| serialize_to_bson(&refusal(&context, on_purge)).unwrap();
    let unbound = (false, reservation.clone(), doc! {});
    let reserved = doc! {RESERVATION: &reservation};
    let at_open = doc! {WORKTREE_REFUSAL: marker(false)};
    let mut both = reserved.clone();
    both.insert(WORKTREE_REFUSAL, marker(false));

    let purge = purged(&context);
    assert_eq!(
        bind(&purge, &reserved),
        (true, reservation.clone(), reserved.clone())
    );
    // The filter keeps the reservation as stored. The refusal is recorded beside it.
    let mut recorded = reservation.clone();
    recorded.insert(WORKTREE_REFUSAL, marker(true));
    assert_eq!(
        bind(&refused(&context, true), &reserved),
        (true, recorded, reserved.clone())
    );
    for proof in [&purge, &refused(&context, true)] {
        for row in [
            doc! {},
            doc! {RESERVATION: {"authority_fence": 3_i64}},
            doc! {RESERVATION: "damaged"},
            both.clone(),
            at_open.clone(),
        ] {
            assert_eq!(bind(proof, &row), unbound, "{row:?}");
        }
    }

    let proof = refused(&context, false);
    assert_eq!(
        bind(&proof, &at_open),
        (true, reservation.clone(), at_open.clone())
    );
    let mut damaged = at_open.clone();
    damaged.insert(RESERVATION, Bson::Null);
    for row in [
        doc! {},
        doc! {WORKTREE_REFUSAL: marker(true)},
        reserved,
        both,
        damaged,
    ] {
        assert_eq!(bind(&proof, &row), unbound, "{row:?}");
    }
}

#[test]
fn a_failed_startup_shows_what_ended_it() {
    let (mut claim, context) = operation();
    claim.agent.conversation.runtime_generation = None;
    let queued = FirstMessageRecord::new(&claim.agent.creation_key, "Inspect", AT).unwrap();
    claim.agent.conversation.first_message = Some(queued.clone());
    let purge = purged(&context);
    let failure = failed(&claim, &context, &purge, RollbackCause::Deadline);
    let (mut agent, mut worktree) = (claim.agent.clone(), claim.worktree.clone());
    let reason = failure
        .project_reason(&mut agent, &mut worktree, &doc! {})
        .unwrap();
    assert_eq!(reason.class, "agent_startup_deadline");
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    let first = agent.conversation.first_message.unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Failed);
    assert_eq!(first.failed_at.as_deref(), Some(AT));
    let proof = failure.purge_proof().unwrap();
    let proof = proof.as_document().unwrap();
    assert_eq!(proof.get_str("kind").unwrap(), "agent_slot");
    assert_eq!(proof.get_i64("authority_fence").unwrap(), 2);

    let checkout = refused(&context, false);
    let failure = failed(&claim, &context, &checkout, RollbackCause::EffectRefused);
    assert_eq!(failure.purge_proof().unwrap(), Bson::Null);
    let (mut agent, mut worktree) = (claim.agent.clone(), claim.worktree.clone());
    let reservation = doc! {
        "open_payload_sha256": "a".repeat(64),
        WORKTREE_REFUSAL: serialize_to_bson(&refusal(&context, false)).unwrap(),
    };
    let reason = failure
        .project_reason(&mut agent, &mut worktree, &reservation)
        .unwrap();
    assert_eq!(reason, refusal(&context, false).failure());
    assert_eq!(worktree.status, WorktreeStatus::Failed);
    assert_eq!(agent.work.cleanup_debt.len(), 1);
    assert_eq!(agent.conversation.first_message, Some(queued));
}

#[test]
fn a_refused_checkout_belongs_to_an_open_without_other_effects() {
    let (mut claim, context) = operation();
    claim.agent.conversation.runtime_generation = None;
    let proof = refused(&context, false);
    let marker = serialize_to_bson(&refusal(&context, false)).unwrap();
    let own = doc! {"open_payload_sha256": "a".repeat(64), WORKTREE_REFUSAL: marker};
    let (mut agent, mut worktree) = (claim.agent.clone(), claim.worktree.clone());
    failed(&claim, &context, &proof, RollbackCause::EffectRefused)
        .project_reason(&mut agent, &mut worktree, &own)
        .unwrap();
    type Change = fn(&mut AgentStartupClaim, &mut Document);
    let changes: [(&str, Change); 8] = [
        ("another refusal", |_, open| {
            open.insert(WORKTREE_REFUSAL, "other");
        }),
        ("no refusal", |_, open| {
            open.remove(WORKTREE_REFUSAL);
        }),
        ("another request", |_, open| {
            open.insert("open_payload_sha256", "b".repeat(64));
        }),
        ("no request", |_, open| {
            open.insert("open_payload_sha256", Bson::Null);
        }),
        ("a skill refusal", |_, open| {
            open.insert(SKILL_FAILURE, Bson::Null);
        }),
        ("a ready Agent", |claim, _| {
            claim.agent.ready_at = Some(AT.into())
        }),
        ("a conversation", |claim, _| {
            claim.agent.conversation.conversation_id = Some("conversation".into())
        }),
        ("a runtime", |claim, _| {
            claim.agent.conversation.runtime_generation = Some(1)
        }),
    ];
    for (what, change) in changes {
        let (mut claim, mut open) = (claim.clone(), own.clone());
        change(&mut claim, &mut open);
        let (mut agent, mut worktree) = (claim.agent.clone(), claim.worktree.clone());
        let refused = failed(&claim, &context, &proof, RollbackCause::EffectRefused)
            .project_reason(&mut agent, &mut worktree, &open)
            .map_err(corrupt);
        let text = "Agent checkout refusal disagrees with its original Open";
        assert_eq!(refused.unwrap_err(), text, "{what}");
        assert_eq!((agent, worktree), (claim.agent, claim.worktree), "{what}");
    }
    // An earlier cleanup or receipt is another effect as well.
    for (debts, receipts) in [(1, 0), (0, 1)] {
        let open = RefusedOpen {
            checkout: Some(&()),
            request: Some("own"),
            skill_refused: false,
            debts,
            receipts,
            ready_at: None,
            conversation: None,
            generation: None,
        };
        assert!(!refused_open_fits(&open, "own", |()| true));
    }
}

#[test]
fn only_a_repairable_checkout_keeps_its_command() {
    let (mut claim, context) = operation();
    let (purge, checkout) = (purged(&context), refused(&context, true));
    let trigger = AgentOrigin::Trigger {
        trigger_id: "trigger".into(),
        launch_id: "launch".into(),
    };
    let lifecycle = AgentOrigin::Lifecycle {
        operation_id: "operation".into(),
    };
    for (origin, keeps) in [
        (AgentOrigin::Manual, true),
        (AgentOrigin::WorkspaceProfile { index: 1 }, true),
        (lifecycle, false),
        (trigger, false),
    ] {
        claim.agent.origin = origin;
        let retained =
            |proof| failed(&claim, &context, proof, RollbackCause::EffectRefused).retains_command();
        assert_eq!(retained(&checkout), keeps, "{:?}", claim.agent.origin);
        assert!(!retained(&purge), "{:?}", claim.agent.origin);
    }
}

/// The durable first command that the application would read, and the one that it failed.
static COMMAND: Mutex<Option<StartupCommandWitness>> = Mutex::new(None);
static FAILED: Mutex<Option<(u64, AdmissionReceipt, Option<String>)>> = Mutex::new(None);

fn read_command<'a>(
    _: &'a UnansweredStore,
    _: &'a Document,
    agent: &'a Agent,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>> {
    Box::pin(async move {
        assert_eq!(agent.id.as_str(), "agt_fixture");
        Ok(COMMAND.lock().unwrap().take().expect("one read"))
    })
}

fn fail_command<'a>(
    _: &'a UnansweredStore,
    _: &'a mut ClientSession,
    fence: u64,
    command: &'a AdmissionReceipt,
    hold: Option<&'a str>,
    failure: &'a CommandFailure,
) -> BoxFuture<'a, Result<(), CommandApplyError>> {
    Box::pin(async move {
        assert_eq!(failure.at, AT);
        *FAILED.lock().unwrap() = Some((fence, command.clone(), hold.map(str::to_owned)));
        Ok(())
    })
}

#[tokio::test]
async fn a_startup_ends_only_with_its_claimed_command() {
    let (client, _) = server(|_, _| accepted()).await;
    let store = UnansweredStore::on(client.clone(), true);
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let (mut claim, context) = operation();
    claim.agent.origin = AgentOrigin::Manual;
    let own = command().receipt;
    let mut other = own.clone();
    other.envelope.agent_id = AgentId("agt_other".into());
    let (purge, checkout) = (purged(&context), refused(&context, false));
    let hold = || Some("hold".to_owned());
    let failure = CommandFailure {
        code: CommandFailureCode::AgentUnavailable,
        at: AT.into(),
    };
    // The claimed command, the stored one, whether it is pending, the proof and what must happen.
    let paid = Some((Some(own.clone()), hold()));
    let fails = Ok(Some((7, own.clone(), hold())));
    let conflict = Err(SandboxStoreError::Conflict);
    let orphan = SandboxStoreError::InvalidTransaction("Startup hold has no original command");
    for (index, (claimed, stored, pending, proof, expected)) in [
        (
            (Some(own.clone()), hold()),
            paid.clone(),
            false,
            &purge,
            fails,
        ),
        (
            (Some(own.clone()), hold()),
            paid.clone(),
            true,
            &checkout,
            Ok(None),
        ),
        (
            (Some(own.clone()), hold()),
            paid.clone(),
            false,
            &checkout,
            conflict.clone(),
        ),
        (
            (Some(other), hold()),
            paid.clone(),
            true,
            &purge,
            conflict.clone(),
        ),
        (
            (Some(own.clone()), None),
            paid.clone(),
            true,
            &purge,
            conflict.clone(),
        ),
        ((None, None), paid, true, &purge, conflict),
        ((None, None), Some((None, None)), false, &checkout, Ok(None)),
        (
            (None, hold()),
            Some((None, hold())),
            false,
            &purge,
            Err(orphan),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        (claim.first_command, claim.first_command_hold) = claimed;
        *COMMAND.lock().unwrap() = stored.map(|(receipt, hold)| StartupCommandWitness {
            receipt,
            hold,
            pending,
        });
        let startup = failed(&claim, &context, proof, RollbackCause::EffectRefused);
        let mut result = startup
            .check_startup_command(&store, read_command, &mut scope, &doc! {}, &claim.agent)
            .await;
        if result.is_ok() {
            result = startup
                .settle_command(&store, fail_command, &mut scope, 7, &failure)
                .await;
        }
        let seen = result.map(|()| FAILED.lock().unwrap().take());
        assert_eq!(
            seen.map_err(ApplyError::into_store),
            expected,
            "case {index}"
        );
    }
}
