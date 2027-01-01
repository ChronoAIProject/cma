use std::time::{Duration, SystemTime};

use cma_core_store::{
    agent_title_state::{
        claim_fields,
        effect::{initial_fields, legacy_unknown_fields},
        mutation::rules::{ClaimMode, Effect, Source},
        read_title_state,
    },
    agent_titles::{
        attempts::{failed_before_commit, rules::*, AttemptEnd},
        claims::{rules::*, *},
        write_errors::ApplyError,
    },
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::{
    sandbox::{
        store::SandboxStoreError, Agent, AgentStatus, AgentTitleClaim, AgentTitleClaimMode,
        AgentTitleClaimRequest, AgentTitleStoreError, RuntimeBinding, Sandbox, SandboxStatus,
    },
    AgentId,
};
use mongodb::bson::{doc, Bson, DateTime, Document};

use super::retained_decisions::{agent, sandbox};

fn request(holder: &str) -> AgentTitleClaimRequest {
    AgentTitleClaimRequest::new(AgentId("agt_fixture".into()), holder)
}

fn claim() -> AgentTitleClaim {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    AgentTitleClaim::acquired(
        request("worker"),
        AgentTitleClaimMode::Generate,
        start,
        start + Duration::from_secs(45),
    )
    .with_attempts(1)
}

fn running() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(2),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    sandbox
}

#[test]
fn a_holder_needs_a_usable_name() {
    assert!(title_holder_allowed(false, 256));
    assert!(!title_holder_allowed(false, 257));
    assert!(!title_holder_allowed(true, 1));

    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    assert_eq!(
        requested_times(&request("worker"), start).unwrap(),
        (DateTime::from_millis(1_000), DateTime::from_millis(46_000))
    );
    for holder in ["", " \t", "w".repeat(257).as_str()] {
        assert!(matches!(
            requested_times(&request(holder), start),
            Err(AgentTitleStoreError::InvalidClaim)
        ));
    }
    assert!(matches!(
        requested_times(
            &request("worker"),
            SystemTime::UNIX_EPOCH - Duration::from_millis(1)
        ),
        Err(AgentTitleStoreError::InvalidClaim)
    ));
}

#[test]
fn retained_effects_use_the_database_clock() {
    assert!(!title_claim_server_time(false, Effect::Legacy));
    assert!(title_claim_server_time(true, Effect::Legacy));
    for effect in [
        Effect::Ready,
        Effect::Unresolved,
        Effect::Accepted("A title"),
    ] {
        assert!(title_claim_server_time(false, effect));
        assert!(title_claim_server_time(true, effect));
    }
}

#[test]
fn a_claim_ends_after_its_exact_duration() {
    assert_eq!(title_claim_end(1_000, 45_000), Some(46_000));
    assert_eq!(title_claim_end(-1_000, 45_000), Some(44_000));
    assert_eq!(title_claim_end(i64::MAX - 1, 1), Some(i64::MAX));
    assert_eq!(title_claim_end(i64::MAX, 1), None);
    assert_eq!(title_claim_end(i64::MIN, i64::MAX as u128 + 1), None);
}

#[test]
fn only_an_open_title_is_admitted() {
    use TitleAdmission::{Admitted, ReadTranscript, Settled};
    let accepted = Effect::Accepted("A title");
    for (stored, effect, expected) in [
        (None, Effect::Legacy, ReadTranscript),
        (None, Effect::Ready, ReadTranscript),
        (None, Effect::Unresolved, ReadTranscript),
        (None, accepted, Admitted),
        (Some(Source::Fallback), Effect::Legacy, ReadTranscript),
        (Some(Source::Fallback), Effect::Ready, ReadTranscript),
        (Some(Source::Fallback), Effect::Unresolved, Settled),
        (Some(Source::Fallback), accepted, Admitted),
        (Some(Source::Generated), accepted, Settled),
        (Some(Source::User), Effect::Ready, Settled),
    ] {
        for status in [
            AgentStatus::Starting,
            AgentStatus::Ready,
            AgentStatus::Working,
            AgentStatus::WaitingApproval,
            AgentStatus::Paused,
            AgentStatus::Stopping,
            AgentStatus::Stopped,
            AgentStatus::Restarting,
            AgentStatus::Deleting,
            AgentStatus::Failed,
        ] {
            assert_eq!(title_admission(status, stored, effect), expected);
        }
        assert_eq!(
            title_admission(AgentStatus::Deleted, stored, effect),
            Settled
        );
    }
}

#[test]
fn a_live_lease_returns_only_to_its_request() {
    for same_request in [false, true] {
        assert_eq!(
            title_lease_hold(46_000, same_request, 46_000),
            TitleLeaseHold::Free
        );
    }
    assert_eq!(
        title_lease_hold(46_000, true, 45_999),
        TitleLeaseHold::SameRequest
    );
    assert_eq!(
        title_lease_hold(46_000, false, 45_999),
        TitleLeaseHold::OtherRequest
    );
}

#[test]
fn the_last_attempt_allows_only_the_fallback() {
    let plan = |mode, attempts| Some(TitleClaimPlan { mode, attempts });
    let generate = ClaimMode::Generate;
    let fallback = ClaimMode::FallbackOnly;
    for effect in [Effect::Legacy, Effect::Ready] {
        assert_eq!(title_claim_plan(effect, true, 0, 3), plan(generate, 1));
        assert_eq!(title_claim_plan(effect, true, 2, 3), plan(generate, 3));
        assert_eq!(title_claim_plan(effect, true, 3, 3), plan(fallback, 3));
        assert_eq!(title_claim_plan(effect, false, 0, 3), None);
    }
    assert_eq!(
        title_claim_plan(Effect::Unresolved, true, 1, 3),
        plan(fallback, 1)
    );
    assert_eq!(title_claim_plan(Effect::Unresolved, false, 1, 3), None);
    for due in [false, true] {
        assert_eq!(
            title_claim_plan(Effect::Accepted("A title"), due, 3, 3),
            plan(generate, 3)
        );
    }
}

#[test]
fn custody_starts_once_with_the_known_history() {
    use TitleCustodyStart::{Ready, Unchanged, Unresolved};
    assert_eq!(title_custody_start(true, Effect::Legacy, false), Ready);
    assert_eq!(title_custody_start(true, Effect::Legacy, true), Unresolved);
    for attempted in [false, true] {
        assert_eq!(
            title_custody_start(false, Effect::Legacy, attempted),
            Unchanged
        );
        assert_eq!(
            title_custody_start(true, Effect::Ready, attempted),
            Unchanged
        );
    }
}

#[test]
fn a_claimant_needs_the_time_of_the_database() {
    let read = |_: &Document| Ok(agent());
    let mut row = doc! {"title_server_now": DateTime::from_millis(1_000)};
    let (found, state, now) = title_claimant(&row, read).unwrap_or_else(|_| panic!("a claimant"));
    assert_eq!((found, now), (agent(), DateTime::from_millis(1_000)));
    assert!(state.stored.is_none() && state.lease.is_none());

    row.insert("title_server_now", 1_000_i64);
    for row in [row, doc! {}] {
        assert!(matches!(
            title_claimant(&row, read),
            Err(ApplyError::Domain(AgentTitleStoreError::Corrupt))
        ));
    }
    assert!(matches!(
        title_claimant(&doc! {}, |_| Err(SandboxStoreError::NotFound)),
        Err(ApplyError::Domain(AgentTitleStoreError::NotFound))
    ));
}

#[test]
fn a_new_claim_fixes_the_unchanged_agent_and_its_fields() {
    let agent = agent();
    let claim = claim();
    let lineage = doc! {"sandbox_id": "sbx_lifecycle"};
    let unchanged = doc! {
        "channel_reuse_cleanup_execution": {"$exists": false},
        "_id": "agt_fixture",
        "document_schema_version": {"$in": [1_i64, 2_i64]},
        "revision": 5_i64,
        "last_seq": 0_i64,
        "record.conversation.last_seq": 0_i64,
        "title": Bson::Null,
        "record.title": Bson::Null,
    };
    let mut fenced = unchanged.clone();
    fenced.insert(
        "$expr",
        doc! {"$lt": ["$$NOW", DateTime::from_millis(46_000)]},
    );
    let empty = Document::new();
    for (row, custody, filter, start) in [
        (&empty, false, &unchanged, Document::new()),
        (&empty, true, &fenced, initial_fields()),
        (
            &doc! {"title_attempted": true},
            true,
            &fenced,
            legacy_unknown_fields(),
        ),
        (&initial_fields(), true, &fenced, Document::new()),
        (&initial_fields(), false, &fenced, Document::new()),
    ] {
        let state = read_title_state(row, &agent).unwrap_or_else(|_| panic!("a title state"));
        let mut fields = claim_fields(&claim, false);
        fields.insert(CLAIM_LINEAGE, lineage.clone());
        fields.extend(start);
        assert_eq!(
            title_claim_write(&agent, &state, &claim, lineage.clone(), custody),
            (filter.clone(), fields)
        );
    }
}

#[test]
fn a_claim_is_bound_to_the_running_sandbox() {
    let parent = running();
    let agent = agent();
    assert_eq!(
        title_lineage(&agent, &parent, &doc! {"op_lease": {"op_fence": 7_i32}}).unwrap(),
        Some(doc! {
            "agent_id": "agt_fixture",
            "sandbox_id": "sbx_lifecycle",
            "owner": "owner",
            "workspace_id": "wks_fixture",
            "worktree_id": "wkt_fixture",
            "conversation_id": Bson::Null,
            "agent_generation": 4_i64,
            "parent_generation": 2_i64,
            "parent_fence": 7_i32,
        })
    );

    let refused: [fn(&mut Agent, &mut Sandbox); 8] = [
        |agent, _| agent.status = AgentStatus::Deleted,
        |agent, _| agent.sandbox_id.0 = "sbx_other".into(),
        |agent, _| agent.owner.0 = "other".into(),
        |agent, _| agent.conversation.runtime_generation = None,
        |agent, _| agent.conversation.runtime_generation = Some(0),
        |_, parent| parent.status = SandboxStatus::Paused,
        |_, parent| parent.runtime = None,
        |_, parent| parent.runtime.as_mut().unwrap().provision_generation = Some(0),
    ];
    for change in refused {
        let (mut agent, mut parent) = (agent.clone(), parent.clone());
        change(&mut agent, &mut parent);
        assert_eq!(title_lineage(&agent, &parent, &doc! {}).unwrap(), None);
    }

    let corrupt: [fn(&mut Agent, &mut Sandbox); 2] = [
        |agent, _| agent.conversation.runtime_generation = Some(u64::MAX),
        |_, parent| parent.runtime.as_mut().unwrap().provision_generation = Some(u64::MAX),
    ];
    for change in corrupt {
        let (mut agent, mut parent) = (agent.clone(), parent.clone());
        change(&mut agent, &mut parent);
        assert!(matches!(
            title_lineage(&agent, &parent, &doc! {}),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
    assert!(matches!(
        title_lineage(&agent, &parent, &doc! {"op_lease": {"op_fence": 0_i64}}),
        Err(AgentTitleStoreError::Corrupt)
    ));
}

#[test]
fn each_stored_fence_is_named_by_its_type() {
    assert_eq!(stored_parent_fence(&doc! {}), StoredParentFence::NoLease);
    for (name, value) in super::bson_values::every_value() {
        let lease = match name {
            "Null" => StoredParentFence::NoLease,
            _ => StoredParentFence::Malformed,
        };
        assert_eq!(
            stored_parent_fence(&doc! {"op_lease": value.clone()}),
            lease,
            "{name}"
        );
        let fence = match name {
            "Int32" => StoredParentFence::Int32(2),
            "Int64" => StoredParentFence::Int64(3),
            _ => StoredParentFence::Malformed,
        };
        assert_eq!(
            stored_parent_fence(&doc! {"op_lease": {"op_fence": value}}),
            fence,
            "{name}"
        );
    }
    for (fence, valid) in [
        (StoredParentFence::NoLease, true),
        (StoredParentFence::Int32(1), true),
        (StoredParentFence::Int32(0), false),
        (StoredParentFence::Int64(1), true),
        (StoredParentFence::Int64(-1), false),
        (StoredParentFence::Malformed, false),
    ] {
        assert_eq!(title_parent_fence_valid(fence), valid);
    }
}

#[test]
fn a_parent_filter_binds_the_whole_lineage() {
    let row = doc! {"revision": 7_i64, "op_lease": {"op_fence": 3_i64}};
    let lineage =
        doc! {"sandbox_id": "sbx_lifecycle", "owner": "owner", "parent_generation": 2_i64};
    assert_eq!(
        title_parent_filter(&row, &lineage).unwrap(),
        doc! {
            "_id": "sbx_lifecycle",
            "owner": "owner",
            "status": "active",
            "revision": 7_i64,
            "record.revision": 7_i64,
            "record.runtime.provision_generation": 2_i64,
            "op_lease.op_fence": 3_i64,
            "channel_reuse_cleanup_execution": {"$exists": false},
        }
    );
    let free = title_parent_filter(&doc! {"revision": 7_i64}, &lineage).unwrap();
    assert_eq!(free.get("op_lease.op_fence"), Some(&Bson::Null));

    for field in ["sandbox_id", "owner", "parent_generation"] {
        let mut partial = lineage.clone();
        partial.remove(field);
        assert!(matches!(
            title_parent_filter(&row, &partial),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
    for row in [
        doc! {},
        doc! {"revision": 7_i64, "op_lease": {"op_fence": 0_i64}},
    ] {
        assert!(matches!(
            title_parent_filter(&row, &lineage),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
}

#[test]
fn a_filter_never_matches_an_unsigned_coordinate() {
    assert_eq!(title_filter_coordinate(0), 0);
    assert_eq!(title_filter_coordinate(i64::MAX as u64), i64::MAX);
    assert_eq!(title_filter_coordinate(i64::MAX as u64 + 1), i64::MIN);

    let mut agent = agent();
    agent.revision = u64::MAX;
    agent.conversation.last_seq = 9;
    let filter = current_agent_filter(&agent);
    assert_eq!(filter.get_i64("revision").unwrap(), i64::MIN);
    assert_eq!(filter.get_i64("last_seq").unwrap(), 9);
    assert_eq!(filter.get_i64("record.conversation.last_seq").unwrap(), 9);
}

#[test]
fn an_unknown_commit_needs_its_lease_and_transcript() {
    for (held, transcript, confirmed) in [
        (true, Some(true), true),
        (true, Some(false), false),
        (true, None, false),
        (false, Some(true), false),
        (false, None, false),
    ] {
        assert_eq!(title_claim_confirmed(held, transcript), confirmed);
    }
}

/// The log of an Agent that has answered its first question. The turn ends at 5.
pub(super) fn first_turn(agent: &Agent) -> Vec<Document> {
    use cma_core_store::agent_log_codec::log_document;
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};

    let kinds = [
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 2,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 2 },
    ];
    let entries = (1..).zip(kinds).map(|(seq, kind)| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind,
    });
    entries.map(|entry| log_document(&entry).unwrap()).collect()
}

#[tokio::test]
async fn a_claim_reads_the_whole_turn_of_its_agent() {
    use super::{
        agent_log_conversation::in_segments,
        agent_log_legacy_proof::{agent_at, steps, LentStore},
        played_server::{page, refused},
    };

    let (store, server) = LentStore::played(false).await;
    let agent = agent_at(5);
    let log = first_turn(&agent);
    let read = async |rows: Vec<Document>, log: &[Document]| {
        {
            let mut server = server.lock().unwrap();
            server.finds.clear();
            for row in rows {
                server.find("agents", page(vec![row]));
            }
            server.find("agent_log", page(log.to_vec()));
        }
        let mut session = store.transaction(&server).await;
        let transcript = claim_transcript(store.logs(), &agent, &mut session).await;
        let steps = steps(&server);
        let _ = session.abort_transaction().await;
        (transcript, steps)
    };

    let row = doc! { "last": 5_i64, "document_schema_version": 1_i64 };
    let (transcript, asked) = read(vec![row.clone(); 2], &log).await;
    let transcript = transcript.ok().unwrap().unwrap();
    assert_eq!(transcript.turn_sequence(), 2);
    assert_eq!(transcript.owner_message(), "question");
    assert_eq!(
        asked,
        ["find agents in", "find agents in", "find agent_log in"]
    );

    // A log with a gap is damaged, and the scan ends the transaction to close it.
    let (damaged, asked) = read(vec![row.clone(); 2], &log[..4]).await;
    assert!(matches!(
        damaged,
        Err(ApplyError::Domain(AgentTitleStoreError::SequenceConflict))
    ));
    assert!(
        asked.contains(&"abortTransaction in".to_owned()),
        "{asked:?}"
    );

    // Without its Agent there is no claim, and a segmented Agent is never scanned.
    let (missing, asked) = read(vec![], &log).await;
    assert!(matches!(
        missing,
        Err(ApplyError::Domain(AgentTitleStoreError::NotFound))
    ));
    assert_eq!(asked, ["find agents in"]);
    let (segmented, asked) = read(vec![in_segments(row)], &log).await;
    assert!(segmented.is_err());
    assert!(
        !asked.contains(&"find agent_log in".to_owned()),
        "{asked:?}"
    );

    server.lock().unwrap().finds.clear();
    server.lock().unwrap().find("agents", refused());
    let mut session = store.transaction(&server).await;
    let refusal = claim_transcript(store.logs(), &agent, &mut session).await;
    assert!(matches!(refusal, Err(ApplyError::Driver(_))));
}

#[tokio::test]
async fn a_failure_before_the_commit_keeps_its_kind() {
    assert!(matches!(
        failed_before_commit::<(), ()>(ApplyError::Domain(AgentTitleStoreError::InvalidClaim)),
        AttemptEnd::Refused(AgentTitleStoreError::InvalidClaim)
    ));
    let transient = "TransientTransactionError";
    let unknown = "UnknownTransactionCommitResult";
    for (labels, repeated) in [
        (vec![transient], true),
        (vec![], false),
        (vec![transient, unknown], false),
    ] {
        let reply = doc! {"ok": 0, "code": 112, "errmsg": "fixture", "errorLabels": labels};
        let peer = super::mongo_peer::Peer::start([reply]).await;
        let agents = peer
            .client
            .database("peer")
            .collection::<Document>("agents");
        let error = agents
            .update_one(doc! {}, doc! {"$set": {"title": "A title"}})
            .await
            .unwrap_err();
        assert!(matches!(
            failed_before_commit::<(), ()>(ApplyError::Driver(error)),
            AttemptEnd::Driver { transient } if transient == repeated
        ));
    }
}

#[test]
fn an_unknown_commit_is_proved_and_never_repeated() {
    type End = TitleAttemptEnd<&'static str, &'static str, &'static str, (), u32>;
    type Next = TitleAttemptNext<&'static str, &'static str, &'static str, u32>;
    let sent = |outcome, at| End::Sent {
        written: "title",
        outcome,
        at,
    };
    let proof = Next::Prove {
        written: "title",
        at: 7,
    };
    for (end, expected) in [
        (End::Settled("held"), Next::Settled("held")),
        (End::Refused("invalid"), Next::Refuse("invalid")),
        (End::Driver { transient: true }, Next::Again),
        (End::Driver { transient: false }, Next::Unavailable),
        (
            sent(CommitResolution::Committed, Some(7)),
            Next::Committed("title"),
        ),
        (
            sent(CommitResolution::Committed, None),
            Next::Committed("title"),
        ),
        (sent(CommitResolution::Retry(()), Some(7)), Next::Again),
        (sent(CommitResolution::Unknown(()), Some(7)), proof),
        (sent(CommitResolution::Unknown(()), None), Next::Unavailable),
        (
            sent(CommitResolution::Failed(()), Some(7)),
            Next::Unavailable,
        ),
    ] {
        assert_eq!(title_attempt_next(end), expected);
    }
}
