use cma_core_store::{
    agent_log_storage::publication_admission::PublicationIdentity,
    agent_worker_transaction::adoption_witness::{
        blocks_claim, expired, identity, matches_source, pending_step, rules::ReplacementFence,
        startup_publication, State, Witness, FIELD,
    },
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::AgentWorkMutation,
    Agent, AgentLogKind, AgentStatus,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};

/// A lease that ends in the year 2100, so the real clock never reaches it.
const FAR: i64 = 4_102_444_800_000;
const AT: &str = "2026-09-05T00:31:00Z";

fn lineage() -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    }
}

pub(super) fn starting() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Starting;
    agent.ready_at = None;
    agent.conversation.last_seq = 9;
    agent.work.original_open = serde_json::from_value(serde_json::json!({
        "step": "open_conversation", "operation_id": format!("agent:{}:open:v1", agent.id),
        "request_sha256": "a".repeat(64), "completed_at": AT,
    }))
    .unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::StartAgent,
        "worker".into(),
        1_000,
    )
    .unwrap();
    lease.lease_until_ms = FAR;
    lease.deadline_at_ms = FAR + 5_000;
    agent.hydrate_operation_lease(Some(lease));
    agent
}

fn mutation(current: &Agent) -> AgentWorkMutation {
    let mut next = current.clone();
    next.conversation.last_seq += 2;
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_lease().unwrap().op_fence,
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: vec![
            AgentLogKind::Stopped {
                reason: "owner".into(),
            },
            AgentLogKind::Deleted,
        ],
    }
}

pub(super) fn admitted(current: &Agent) -> Witness {
    let mutation = mutation(current);
    let operation = identity(&mutation, &lineage()).ok().unwrap();
    Witness::new(current, &mutation, lineage(), operation)
        .ok()
        .unwrap()
}

fn row(witness: &Witness) -> Document {
    doc! {FIELD: witness.document().ok().unwrap()}
}

fn with(witness: &Witness, field: &str, value: impl Into<Bson>) -> Document {
    let mut stored = witness.document().ok().unwrap();
    stored.insert(field, value);
    doc! {FIELD: stored}
}

pub(super) fn in_state(witness: &Witness, state: State) -> Witness {
    let mut witness = witness.clone();
    witness.state = state;
    witness
}

#[test]
fn a_stored_witness_keeps_its_exact_form() {
    let agent = starting();
    let witness = admitted(&agent);
    let stored = witness.document().ok().unwrap();
    assert_eq!(
        stored.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "version",
            "state",
            "expected_revision",
            "expected_seq",
            "fence",
            "expires_at",
            "incarnation",
            "lineage",
            "source_digest",
            "effect_digest",
            "key",
            "fingerprint",
            "appended_at",
        ]
    );
    assert_eq!(stored.get_str("state").unwrap(), "admitted");
    let read = Witness::read(&row(&witness)).ok().unwrap();
    assert!(read == Some(witness.clone()));
    assert!(Witness::read(&doc! {}).ok().unwrap().is_none());

    let digest = |subtype, length| Binary {
        subtype,
        bytes: vec![7; length],
    };
    for (field, value) in [
        ("version", Bson::Int64(2)),
        ("key", "worker:other".into()),
        ("fence", Bson::Int64(99)),
        ("lineage", digest(BinarySubtype::Generic, 31).into()),
        (
            "source_digest",
            digest(BinarySubtype::UserDefined(128), 32).into(),
        ),
        ("effect_digest", digest(BinarySubtype::Generic, 33).into()),
        ("fingerprint", digest(BinarySubtype::Generic, 0).into()),
        ("expires_at", "not a time".into()),
        ("appended_at", "not a time".into()),
        ("unknown", "field".into()),
    ] {
        assert!(
            Witness::read(&with(&witness, field, value)).is_err(),
            "{field}"
        );
    }
}

#[test]
fn a_witness_binds_the_earlier_lease_end() {
    let end = |lease_until, deadline| {
        let mut agent = starting();
        let mut lease = agent.operation_lease().unwrap().clone();
        lease.lease_until_ms = lease_until;
        lease.deadline_at_ms = deadline;
        agent.hydrate_operation_lease(Some(lease));
        let mutation = mutation(&agent);
        let operation = identity(&mutation, &lineage()).ok().unwrap();
        let witness = Witness::new(&agent, &mutation, lineage(), operation).ok()?;
        let stored = witness.document().ok().unwrap();
        Some(stored.get_str("expires_at").unwrap().to_owned())
    };
    assert_eq!(end(1_000, 9_000).as_deref(), Some("1970-01-01T00:00:01Z"));
    assert_eq!(end(9_000, 1_000).as_deref(), Some("1970-01-01T00:00:01Z"));
    assert_eq!(end(-1, 9_000), None);
}

#[test]
fn a_lease_ends_at_its_recorded_second() {
    let witness = admitted(&starting());
    assert!(witness.lease_live());
    assert!(!expired(&witness, "2099-12-31T23:59:59Z"));
    assert!(expired(&witness, "2100-01-01T00:00:00Z"));
    assert!(!expired(&witness, "not a time"));
}

#[test]
fn a_retry_must_name_the_same_operation() {
    let agent = starting();
    let witness = admitted(&agent);
    let original = witness.operation();
    assert!(witness.require_operation(&original).is_ok());
    for changed in [
        PublicationIdentity {
            key: "other".into(),
            ..original.clone()
        },
        PublicationIdentity {
            fingerprint: lineage(),
            ..original.clone()
        },
        PublicationIdentity {
            appended_at: "2026-09-05T00:31:01Z".into(),
            ..original.clone()
        },
    ] {
        assert!(witness.require_operation(&changed).is_err());
    }
    // Another mutation of the same revision and fence is another operation.
    let mut other = mutation(&agent);
    other.agent_logs.pop();
    let other = identity(&other, &lineage()).ok().unwrap();
    assert_eq!(other.key, original.key);
    assert_ne!(other.fingerprint, original.fingerprint);
}

#[test]
fn a_witness_continues_only_its_unchanged_agent() {
    let agent = starting();
    let witness = admitted(&agent);
    let original = mutation(&agent);
    assert!(witness.require_source(&agent, &original).is_ok());
    for state in [State::Published, State::Retired] {
        assert!(in_state(&witness, state)
            .require_source(&agent, &original)
            .is_err());
    }
    let changed: [fn(&mut Agent); 5] = [
        |agent| agent.revision += 1,
        |agent| agent.conversation.last_seq += 1,
        |agent| agent.created_at = "2026-09-04T00:00:00Z".into(),
        |agent| agent.hydrate_operation_lease(None),
        |agent| {
            let mut lease = agent.operation_lease().unwrap().clone();
            lease.owner_member = "another".into();
            agent.hydrate_operation_lease(Some(lease));
        },
    ];
    for change in changed {
        let mut current = agent.clone();
        change(&mut current);
        assert!(witness.require_source(&current, &original).is_err());
    }
}

#[test]
fn a_published_row_is_checked_against_its_witness() {
    let agent = starting();
    let witness = admitted(&agent);
    let matches = |agent: &Agent| matches_source(&witness, agent).ok().unwrap();
    assert!(matches(&agent));
    let changed: [fn(&mut Agent); 4] = [
        |agent| agent.revision += 1,
        |agent| agent.title = Some("Another title".into()),
        |agent| agent.hydrate_operation_lease(None),
        |agent| {
            let mut lease = agent.operation_lease().unwrap().clone();
            lease.lease_until_ms -= 1_000;
            agent.hydrate_operation_lease(Some(lease));
        },
    ];
    for change in changed {
        let mut current = agent.clone();
        change(&mut current);
        assert!(!matches(&current));
    }
}

#[test]
fn a_retired_witness_allows_only_the_same_effect() {
    let agent = starting();
    let witness = admitted(&agent);
    let retired = in_state(&witness, State::Retired);
    let mut later = agent.clone();
    later.revision += 1;
    let mut lease = later.operation_lease().unwrap().clone();
    lease.op_fence += 1;
    later.hydrate_operation_lease(Some(lease));
    // The lease, the fence, the revision and the update time are not part of the effect.
    later.work.next_fence += 1;
    later.updated_at = "2026-09-05T00:32:00Z".into();
    assert!(retired.permits_replacement(&later));
    assert!(!witness.permits_replacement(&later));
    assert!(!retired.permits_replacement(&agent));

    let fence = |witness: &Witness, agent: &Agent, adoption| {
        witness.replacement_fence(agent, adoption).unwrap()
    };
    assert_eq!(fence(&witness, &later, true), ReplacementFence::Refuse);
    assert_eq!(
        fence(&in_state(&witness, State::Published), &later, false),
        ReplacementFence::Allow
    );
    assert_eq!(
        fence(&retired, &later, true),
        ReplacementFence::CheckLineage
    );
    assert_eq!(fence(&retired, &later, false), ReplacementFence::Refuse);

    let mut edited = later.clone();
    edited.title = Some("Another title".into());
    assert!(!retired.permits_replacement(&edited));
    assert_eq!(fence(&retired, &edited, true), ReplacementFence::Refuse);
    let mut longer = later;
    longer.conversation.last_seq += 1;
    assert!(!retired.permits_replacement(&longer));
    assert_eq!(fence(&retired, &longer, true), ReplacementFence::Refuse);
}

#[test]
fn original_logs_follow_the_witnessed_sequence() {
    let agent = starting();
    let witness = admitted(&agent);
    let mut original = mutation(&agent);
    let logs = witness.logs(&original).ok().unwrap();
    let placed: Vec<_> = logs
        .iter()
        .map(|entry| (entry.seq, entry.appended_at.as_str()))
        .collect();
    assert_eq!(placed, [(10, AT), (11, AT)]);
    assert!(logs.iter().all(|entry| entry.agent_id == agent.id));
    assert!(matches!(logs[1].kind, AgentLogKind::Deleted));
    original.agent.conversation.last_seq += 1;
    assert!(witness.logs(&original).is_err());
}

#[test]
fn only_an_executing_start_or_restart_is_pending() {
    let agent = starting();
    assert!(startup_publication(&agent) && pending_step(&agent));
    let mut unopened = agent.clone();
    unopened.work.original_open = None;
    assert!(!startup_publication(&unopened) && !pending_step(&unopened));
    let mut deleted = agent.clone();
    deleted.deleted_at = Some(AT.into());
    assert!(startup_publication(&deleted) && !pending_step(&deleted));
    let mut idle = agent.clone();
    idle.hydrate_operation_lease(None);
    assert!(!pending_step(&idle));

    let mut restarting = agent;
    restarting.status = AgentStatus::Restarting;
    let mut lease = restarting.operation_lease().unwrap().clone();
    lease.op_kind = MajorOpKind::RestartAgent;
    restarting.hydrate_operation_lease(Some(lease));
    restarting.conversation.conversation_id = Some("conversation".into());
    assert!(pending_step(&restarting) && !startup_publication(&restarting));
    restarting.conversation.conversation_id = None;
    assert!(!pending_step(&restarting));
}

#[test]
fn an_open_witness_blocks_the_next_claim() {
    let agent = starting();
    let witness = admitted(&agent);
    let blocks =
        |state, adoption| blocks_claim(adoption, &row(&in_state(&witness, state)), &agent).unwrap();
    assert!(blocks(State::Admitted, true) && blocks(State::Admitted, false));
    assert!(blocks(State::Retired, false) && !blocks(State::Retired, true));
    assert!(!blocks(State::Published, true) && !blocks(State::Published, false));
    assert!(!blocks_claim(true, &doc! {}, &agent).unwrap());

    // Only a pending step reads the witness, so another step accepts a damaged one.
    let damaged = with(&witness, "version", 2_i64);
    assert!(blocks_claim(true, &damaged, &agent).is_err());
    let mut ready = agent.clone();
    ready.status = AgentStatus::Ready;
    assert!(!blocks_claim(true, &damaged, &ready).unwrap());
}

#[test]
fn the_server_checks_the_same_live_lease() {
    let agent = starting();
    let witness = admitted(&agent);
    let fence = i64::try_from(agent.operation_lease().unwrap().op_fence).unwrap();
    let live = doc! {"$and": [
        {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
    ]};
    let expected = |clock: Document| {
        doc! {"$and": [
            {"$in": [{"$type": "$op_lease.op_fence"}, ["long", "int"]]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["long", "int"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["long", "int"]]},
            {"$eq": ["$op_lease.op_fence", fence]},
            {"$eq": ["$op_lease.phase", "executing"]},
            clock,
        ]}
    };
    assert_eq!(witness.lease_server_expression(), expected(live.clone()));
    assert_eq!(
        witness.expired_server_expression(),
        expected(doc! {"$not": [live]})
    );
}
