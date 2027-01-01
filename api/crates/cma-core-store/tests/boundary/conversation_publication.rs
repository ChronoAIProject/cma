use super::{
    agent_log_conversation::{
        answer, checkpoint, conversing, holding, mutation, proved, row, turn_completed, with_proof,
        work, PUBLISHED, TURN, UPDATE,
    },
    agent_log_legacy_proof::{FixtureReads, LentStore},
    conversation_admission::running_turn,
    played_server::{page, refused, sent, Server},
};
use cma_core_store::{
    agent_log_segments::{
        conversation::{require_full_log, rules::InstalledCheckpoint, ConversationReceipt},
        read_observation::ReadPort as _,
        TransactionLogError,
    },
    agent_log_storage::scan_telemetry::ScanCaller,
    checkpoint_replay_authority::checkpoint_lease_record,
    conversation_admission::ConversationAuthority,
    conversation_checkpoint_storage::{CheckpointWriteError, CheckpointWritePort},
    conversation_publication::{rules::*, *},
    sandbox_transactions::ApplyError,
};
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceTarget},
    sandbox::{
        agent_io::CommandDispatch,
        binding::BindingConversationAuthority,
        store::{AgentConversationMutation, SandboxMutationGuard, SandboxStoreError},
        Agent, AgentApprovalDecision, AgentLogKind, AgentOperationDelivery, AgentOperationIntent,
        AgentOperationRecord, AgentStatus, Sandbox,
    },
};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession,
};

const NOW: &str = "2026-12-31T00:00:00Z";

type Applied<T> = Result<T, TransactionLogError>;

impl ConversationAuthority for LentStore {
    async fn read_access(
        &self,
        _: &ResourceTarget,
        _: &mut ClientSession,
    ) -> Result<Option<ResourceAccessSnapshot>, Error> {
        unreachable!("no write has an execution fence")
    }

    async fn fence_binding(
        &self,
        _: Option<&BindingConversationAuthority>,
        _: &mut ClientSession,
    ) -> Applied<()> {
        unreachable!("no write has an execution fence")
    }

    async fn check_credit(&self, _: &Sandbox, _: &mut ClientSession) -> Applied<()> {
        self.step("payer")
    }

    async fn record_saved(&self, _: &Sandbox, _: u64, _: &mut ClientSession) -> Applied<()> {
        self.step("meter")
    }

    fn read_sandbox(_: &Document) -> Result<Sandbox, SandboxStoreError> {
        Ok(running_turn().1)
    }

    fn is_personal(_: &Document, _: &Sandbox) -> Result<bool, SandboxStoreError> {
        unreachable!("no command is claimed")
    }

    fn replacement_fields(_: &Sandbox) -> Result<Document, SandboxStoreError> {
        unreachable!("no recovery is paused")
    }
}

impl CheckpointWritePort for LentStore {
    fn lease_record(&self, row: &Document, update_id: &str) -> Document {
        checkpoint_lease_record(row, update_id)
    }

    async fn verify_source(
        &self,
        _: &Agent,
        _: &Document,
        _: &mut ClientSession,
    ) -> Result<(), CheckpointWriteError> {
        self.step("source").map_err(|error| match error {
            TransactionLogError::Domain(error) => CheckpointWriteError::Domain(error),
            TransactionLogError::Driver(error) => CheckpointWriteError::Driver(error),
        })
    }

    fn envelope_filter(
        &self,
        current: &Agent,
        _: &Document,
    ) -> Result<Document, SandboxStoreError> {
        Ok(doc! {"_id": current.id.as_str()})
    }

    async fn write_guarded(
        &self,
        _: &Agent,
        _: u64,
        _: Document,
        update: Document,
        _: &mut ClientSession,
    ) -> Result<bool, CheckpointWriteError> {
        let fence = doc! { "$inc": { "agent_message_replay_fence": 1_i64 } };
        self.effect(if update == fence {
            "replay fence"
        } else {
            "checkpoint"
        });
        Ok(true)
    }
}

impl TurnPublicationPort for LentStore {
    async fn apply_budget(
        &self,
        _: &Agent,
        _: &AgentConversationMutation,
        _: &mut ClientSession,
    ) -> Applied<()> {
        self.step("budget")
    }

    async fn answer_accepted(&self, _: &Agent, _: &mut ClientSession) -> Applied<bool> {
        self.step("answer")?;
        Ok(self.accepts)
    }

    async fn require_first_message(
        &self,
        _: &Agent,
        _: &AgentConversationMutation,
        _: &mut ClientSession,
    ) -> Applied<()> {
        self.step("first message")
    }

    async fn bind_command(
        &self,
        _: &Agent,
        latest_turn: Option<u64>,
        _: &AgentConversationMutation,
        _: &mut ClientSession,
    ) -> Applied<Option<CommandDispatch>> {
        assert_eq!(latest_turn, Some(TURN));
        self.step("command")?;
        Ok(None)
    }
}

#[test]
fn only_an_observed_refusal_ends_a_write() {
    let done = |admitted, paid, accepted| TurnProgress {
        admitted,
        paid,
        accepted,
    };
    assert_eq!(
        turn_step(false, true, done(false, false, None)),
        TurnStep::Admit
    );
    assert_eq!(
        turn_step(true, true, done(false, false, None)),
        TurnStep::Pay
    );
    assert_eq!(
        turn_step(false, true, done(true, false, None)),
        TurnStep::Pay
    );
    assert_eq!(
        turn_step(false, true, done(true, true, None)),
        TurnStep::Ask
    );
    assert_eq!(
        turn_step(false, false, done(true, true, None)),
        TurnStep::Bind
    );
    assert_eq!(
        turn_step(false, true, done(true, true, Some(true))),
        TurnStep::Bind
    );
    assert_eq!(
        turn_step(false, true, done(true, true, Some(false))),
        TurnStep::End
    );
}

/// The Agent of a turn that waits for an approval.
fn waiting() -> Agent {
    let mut agent = conversing(4);
    agent.status = AgentStatus::WaitingApproval;
    agent
}

/// The owner answers this approval. The write holds the guard of the running Sandbox.
fn answering() -> AgentConversationMutation {
    let intent = AgentOperationIntent::AnswerApproval {
        approval_id: "approval".into(),
        decision: AgentApprovalDecision::Allow,
    };
    let operation = AgentOperationRecord::new(5, 4, TURN, intent, NOW.into()).unwrap();
    let logs = vec![
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence: 5,
            operation: operation.intent.kind(),
            state: AgentOperationDelivery::DispatchFenced,
        },
        AgentLogKind::ApprovalResolved {
            approval_id: "approval".into(),
            decision: "allow".into(),
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::WaitingApproval,
            to: AgentStatus::Working,
        },
    ];
    let mut next = conversing(7);
    next.conversation.operation = Some(operation);
    let mut write = mutation(next, logs);
    write.admission_guard = Some(SandboxMutationGuard::capture(&running_turn().1));
    assert!(write.answers_approval());
    write
}

/// Publish on a log without segments, in one transaction, and name every command and lent step of it.
async fn published(
    store: &LentStore,
    server: &Server,
    observed: (Agent, Document),
    write: &AgentConversationMutation,
    installs: InstalledCheckpoint,
) -> (Applied<ConversationReceipt>, Vec<String>) {
    let mut session = store.transaction(server).await;
    let publication = UnsegmentedPublication {
        caller: ScanCaller::ConversationPublication,
        observed,
        mutation: write,
        capacity: None,
        checkpoint: None,
        installs,
        installed: None,
    };
    let result = publish_unsegmented(&work(store), publication, &mut session).await;
    let steps = sent(server);
    let _ = session.abort_transaction().await;
    sent(server);
    store.effects();
    (result, steps)
}

/// Every command and every lent step of an answer that is published, in this order.
/// The proof of the log reads its last row, and then asks for a row behind it.
const ANSWER: [&str; 16] = [
    "running work lent",
    "first message lent",
    "find agent_log",
    "find agent_log",
    "find sandboxes",
    "payer lent",
    "update sandboxes",
    "meter lent",
    "budget lent",
    "answer lent",
    "command lent",
    "update agents",
    "insert agent_log",
    "insert agent_log",
    "insert agent_log",
    "suggestions lent",
];

async fn answered(store: &LentStore, server: &Server) -> (&'static str, Vec<String>) {
    let agent = waiting();
    server.lock().unwrap().finds.clear();
    let row = proved(&agent, row(4), server);
    let sandbox = page(vec![doc! {"row": "sandbox"}]);
    server.lock().unwrap().find("sandboxes", sandbox);
    let installs = InstalledCheckpoint::Carried;
    let (result, steps) = published(store, server, (agent, row), &answering(), installs).await;
    let result = match result {
        Err(TransactionLogError::Domain(SandboxStoreError::AuthorityEnded)) => "ended",
        result => answer(result),
    };
    (result, steps)
}

#[tokio::test]
async fn a_write_is_published_in_one_order() {
    let (mut store, server) = LentStore::played(true).await;
    let (result, steps) = answered(&store, &server).await;
    assert_eq!(steps, ANSWER);
    assert_eq!(result, "stored");

    // A refused step keeps its error, and nothing follows it. The caller ends the transaction.
    let domain = || SandboxStoreError::NotFound.into();
    let driver = || TransactionLogError::Driver(Error::custom("unreadable"));
    for (at, step) in ANSWER.iter().enumerate() {
        let Some(step) = step.strip_suffix(" lent") else {
            continue;
        };
        let refusals: [(fn() -> TransactionLogError, _); 2] =
            [(domain, "absent"), (driver, "driver")];
        for (refusal, expected) in refusals {
            store.refusal = Some((step, refusal));
            let (result, steps) = answered(&store, &server).await;
            assert_eq!((result, steps.len()), (expected, at + 1), "{step}");
            assert_eq!(steps, ANSWER[..=at]);
        }
    }
    store.refusal = None;

    // The Agent row must be the one that was read, and a taken position of the log is a conflict.
    server.lock().unwrap().unmatched = Some("agents");
    let (result, steps) = answered(&store, &server).await;
    assert_eq!((result, steps.len()), ("conflict", 12));
    server.lock().unwrap().unmatched = None;
    let taken = doc! {"index": 0_i32, "code": 11_000_i32, "errmsg": "E11000 duplicate key"};
    let taken = doc! {"ok": 1, "n": 0_i32, "writeErrors": [taken]};
    for (reply, expected) in [(taken, "refused"), (refused(), "driver")] {
        server.lock().unwrap().inserts.push_back(reply);
        let (result, steps) = answered(&store, &server).await;
        assert_eq!((result, steps.len()), (expected, 13));
    }
}

#[tokio::test]
async fn a_late_answer_writes_nothing_after_it() {
    let (mut store, server) = LentStore::played(true).await;
    store.accepts = false;
    let (result, steps) = answered(&store, &server).await;
    assert_eq!(result, "ended");
    assert_eq!(steps, ANSWER[..10]);
    // The Agent, its log and the command of the answer are untouched. What was staged before ends with
    // the transaction of the caller.
    assert!(!steps
        .iter()
        .any(|step| step == "update agents" || step == "insert agent_log"));

    // An unread approval is no refusal. The write may be tried again.
    store.refusal = Some(("answer", || {
        TransactionLogError::Driver(Error::custom("unreadable"))
    }));
    let (result, steps) = answered(&store, &server).await;
    assert_eq!((result, steps.len()), ("driver", 10));

    // A settlement of capacity is not admitted again, and a late answer ends it in the same way.
    store.refusal = None;
    for (accepts, expected) in [
        (false, &["budget lent", "answer lent"][..]),
        (true, &["budget lent", "answer lent", "command lent"]),
    ] {
        store.accepts = accepts;
        let mut session = store.transaction(&server).await;
        let (logs, write) = (store.logs(), answering());
        let bound = bind_domain(logs, &waiting(), Some(TURN), &write, true, &mut session).await;
        assert_eq!(bound.is_ok(), accepts);
        assert_eq!(sent(&server), expected);
        let _ = session.abort_transaction().await;
        sent(&server);
    }
}

#[tokio::test]
async fn a_new_context_waits_for_every_command() {
    assert_eq!(context_boundary(true, None), ContextBoundary::ReadCommands);
    assert_eq!(
        context_boundary(true, Some(true)),
        ContextBoundary::Conflict
    );
    assert_eq!(context_boundary(true, Some(false)), ContextBoundary::Open);
    for unsettled in [None, Some(false), Some(true)] {
        assert_eq!(context_boundary(false, unsettled), ContextBoundary::Open);
    }

    let (store, server) = LentStore::played(true).await;
    let current = conversing(4);
    let other = answering();
    let mut renewing = other.clone();
    let intent = AgentOperationIntent::RefreshContext {
        service_origin: None,
        revision: 1,
        readiness_receipt: "receipt".into(),
        guidance: "guidance".into(),
        previous_guidance: vec![],
        settings: current.settings(),
        working_directory: None,
    };
    renewing
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .intent = intent;
    assert!(renewing.is_managed_context_admission());
    let (read, first) = ("find agent_commands", "first message lent");
    for (write, answer, expected, steps) in [
        (
            &renewing,
            page(vec![doc! {"_id": "open"}]),
            "conflict",
            &[read][..],
        ),
        (&renewing, page(vec![]), "stored", &[read, first]),
        (&renewing, refused(), "driver", &[read]),
        (&other, page(vec![doc! {"_id": "open"}]), "stored", &[first]),
    ] {
        let mut session = store.transaction(&server).await;
        server.lock().unwrap().finds.clear();
        server.lock().unwrap().find("agent_commands", answer);
        let result = validate_preconditions(store.logs(), &current, write, &mut session).await;
        assert_eq!(super::agent_log_conversation::answer(result), expected);
        assert_eq!(sent(&server), steps);
        let _ = session.abort_transaction().await;
        sent(&server);
    }
}

#[test]
fn four_statuses_settle_a_command() {
    let agent = conversing(4);
    let settled = ["completed", "failed", "cancelled", "interrupted"];
    assert_eq!(unsettled_commands().settled, settled);
    assert_eq!(
        unsettled_filter(&agent.id),
        doc! {"agent_id": "agt_fixture", "status": {"$nin": settled.to_vec()}}
    );
}

#[tokio::test]
async fn only_a_settlement_reads_the_head_alone() {
    use InstalledCheckpoint::{Carried, Live, Settlement};
    let plan = |installs| {
        let plan = legacy_plan(installs);
        (plan.head_only, plan.carries)
    };
    assert_eq!(plan(Carried), (false, true));
    assert_eq!(plan(Live), (false, false));
    assert_eq!(plan(Settlement), (true, false));

    let (store, server) = LentStore::played(true).await;
    let write = mutation(conversing(5), vec![turn_completed()]);
    // Without a proof of its log, only a settlement ends before a read of the whole log. The others find
    // the log empty, end the transaction and mark the Agent.
    const MARKED: [&str; 3] = ["find agent_log", "abortTransaction", "update agents"];
    for (installs, expected, after) in [
        (Settlement, "conflict", &[][..]),
        (Carried, "refused", &MARKED),
        (Live, "refused", &MARKED),
    ] {
        server.lock().unwrap().finds.clear();
        let observed = (conversing(4), row(4));
        let (result, steps) = published(&store, &server, observed, &write, installs).await;
        assert_eq!(answer(result), expected, "{installs:?}");
        assert_eq!(steps[..2], ANSWER[..2]);
        assert_eq!(steps[2..], *after, "{installs:?}");
    }

    // A stored checkpoint is carried after the Agent was replaced, and before its entries are added.
    let stored = holding(row(4), &checkpoint(&conversing(4), UPDATE));
    for (installs, carries) in [(Carried, true), (Live, false)] {
        server.lock().unwrap().finds.clear();
        let row = with_proof(stored.clone(), &server);
        server
            .lock()
            .unwrap()
            .find("agents", page(vec![row.clone()]));
        let observed = (FixtureReads::read_agent(&row).unwrap(), row);
        let (result, steps) = published(&store, &server, observed, &write, installs).await;
        assert_eq!(answer(result), "stored");
        let at = |step: &str| steps.iter().position(|found| found == step);
        let carried = at("source lent");
        assert_eq!(carried.is_some(), carries, "{steps:?}");
        if carries {
            assert!(at("update agents") < carried && carried < at("insert agent_log"));
        }
        for step in PUBLISHED {
            assert!(at(&format!("{step} lent")).is_some(), "{step}");
        }
    }
}

#[test]
fn a_scan_is_counted_for_its_writer() {
    assert_eq!(scan_caller(true), ScanCaller::ConversationPublication);
    assert_eq!(scan_caller(false), ScanCaller::Checkpoint);
}

#[test]
fn a_settlement_of_capacity_needs_a_full_log() {
    let full = || SandboxStoreError::AgentLogCapacityExceeded;
    assert_eq!(require_full_log(Err(full())), Ok(()));
    assert_eq!(require_full_log(Ok(true)), Err(SandboxStoreError::Conflict));
    let other = SandboxStoreError::NotFound;
    assert_eq!(require_full_log(Err(other.clone())), Err(other));
}

#[test]
fn every_write_error_keeps_its_kind() {
    let text = |error: TransactionLogError| match error {
        TransactionLogError::Domain(error) => format!("store: {error:?}"),
        TransactionLogError::Driver(error) => format!("driver: {error}"),
    };
    let driver = || Error::custom("unreadable");
    let seen = format!("driver: {}", driver());
    assert_eq!(text(write_refusal(ApplyError::Driver(driver()))), seen);
    let absent = || SandboxStoreError::NotFound;
    assert_eq!(
        text(write_refusal(ApplyError::Domain(absent()))),
        "store: NotFound"
    );
    use CheckpointWriteError::{Domain, Driver, Write};
    assert_eq!(
        text(checkpoint_refusal(Domain(absent()))),
        "store: NotFound"
    );
    assert_eq!(text(checkpoint_refusal(Driver(driver()))), seen);
    // Only the server names a taken key, so every other failure of the write stays with the driver.
    assert_eq!(text(checkpoint_refusal(Write(driver()))), seen);
}
