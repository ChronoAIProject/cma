use cma_core_store::suggestions::{lookup_filter, rules::*};
use layer2_core::{sandbox::agent_io::AnswerContext, AgentId, SubjectId};
use mongodb::bson::doc;

#[test]
fn lookup_uses_the_requested_owner_agent_answer_and_strategy() {
    let supplied = SuggestionScope { turn: 3, answer: 7 };
    let lookup = suggestion_lookup("subject", "agt_fixture", supplied, "contextual-v3");
    assert_eq!(lookup.owner, "subject");
    assert_eq!(lookup.agent, "agt_fixture");
    assert_eq!(lookup.answer, 7);
    assert_eq!(lookup.strategy, "contextual-v3");
    let owner = SubjectId::new("subject");
    let agent = AgentId("agt_fixture".into());
    let scope = AnswerContext {
        turn_sequence: 3,
        answer_sequence: 7,
    };
    assert_eq!(
        lookup_filter(&owner, &agent, &scope),
        doc! {"owner":"subject", "agent_id":"agt_fixture", "answer_sequence":7_i64, "version":"contextual-v3"},
    );
    let invalid = AnswerContext {
        answer_sequence: u64::MAX,
        ..scope
    };
    assert_eq!(
        lookup_filter(&owner, &agent, &invalid)
            .get_i64("answer_sequence")
            .unwrap(),
        -1
    );
}

#[test]
fn scope_requires_both_turn_and_answer() {
    let requested = SuggestionScope { turn: 3, answer: 7 };
    assert!(suggestion_scope_matches(requested, requested));
    assert!(!suggestion_scope_matches(
        SuggestionScope {
            turn: 4,
            ..requested
        },
        requested
    ));
    assert!(!suggestion_scope_matches(
        SuggestionScope {
            answer: 8,
            ..requested
        },
        requested
    ));
    let input = AnswerContext {
        turn_sequence: 11,
        answer_sequence: 19,
    };
    assert_eq!(
        SuggestionScope::from(&input),
        SuggestionScope {
            turn: 11,
            answer: 19
        }
    );
}

#[test]
fn signed_coordinates_keep_the_existing_signed_bit_pattern() {
    assert_eq!(suggestion_signed(0), 0);
    assert_eq!(suggestion_signed(i64::MAX as u64), i64::MAX);
    assert_eq!(suggestion_signed(i64::MAX as u64 + 1), i64::MIN);
    assert_eq!(suggestion_signed(u64::MAX), -1);
}

fn suggestion_work() -> layer2_core::sandbox::suggestions::SuggestionWork {
    use layer2_core::sandbox::suggestions::{
        SuggestionContext, SuggestionStatus, SuggestionWork, STRATEGY_VERSION,
    };

    SuggestionWork {
        id: "suggestion-1".into(),
        owner: SubjectId::new("subject"),
        agent_id: AgentId("agt_fixture".into()),
        scope: AnswerContext {
            turn_sequence: 3,
            answer_sequence: 7,
        },
        completed_sequence: 8,
        strategy_version: STRATEGY_VERSION.into(),
        authority: "fixture-authority".into(),
        status: SuggestionStatus::Running,
        context: SuggestionContext {
            goal: "Inspect the result".into(),
            answer: "The result is available".into(),
            confirmed_resources: Vec::new(),
        },
        set: None,
        created_at_ms: 1000,
        started_at_ms: Some(1010),
        deadline_ms: Some(1070),
        observation: None,
    }
}

#[test]
fn stored_document_keeps_answer_creation_and_deadline_distinct() {
    use cma_core_store::suggestions::{decode, document};
    use mongodb::bson::Bson;

    let mut work = suggestion_work();
    let row = document(&work).unwrap();
    assert_eq!(row.get_i64("answer_sequence").unwrap(), 7);
    assert_eq!(row.get_i64("created_at_ms").unwrap(), 1000);
    assert_eq!(row.get_i64("deadline_ms").unwrap(), 1070);
    assert_eq!(decode(&row).unwrap(), work);
    for (key, wrong) in [
        ("answer_sequence", 1000_i64),
        ("created_at_ms", 1070_i64),
        ("deadline_ms", 1000_i64),
    ] {
        let mut changed = row.clone();
        changed.insert(key, wrong);
        assert!(decode(&changed).is_err());
    }

    work.deadline_ms = None;
    let unpinned = document(&work).unwrap();
    assert_eq!(unpinned.get("deadline_ms"), Some(&Bson::Null));
    assert_eq!(decode(&unpinned).unwrap(), work);
}

fn parent_fence_input(
    revision: u64,
    generation: Option<u64>,
) -> cma_core_store::suggestions::parent::ParentFenceInput<'static> {
    use cma_core_store::suggestions::parent::ParentFenceInput;

    ParentFenceInput {
        sandbox: "sbx_one",
        owner: "tenant",
        revision,
        generation,
        versions: doc! {"$in": [1_i64, 3_i64]},
    }
}

#[test]
fn parent_fence_preserves_the_ordered_guard_and_update() {
    use cma_core_store::suggestions::parent::parent_fence_write;
    use mongodb::bson::serialize_to_vec;

    let fence = parent_fence_write(parent_fence_input(9, Some(5))).unwrap();
    assert_eq!(fence.sandbox, "sbx_one");
    assert_eq!(fence.generation, 5);
    let predicate = doc! {
        "record.id":"sbx_one",
        "document_schema_version":{"$in":[1_i64,3_i64]},
        "owner":"tenant", "record.owner":"tenant",
        "status":"active", "record.status":"active",
        "revision":9_i64, "record.revision":9_i64,
        "ledger_maintenance":{"$exists":false},
        "channel_reuse_cleanup_execution":{"$exists":false},
    };
    assert_eq!(
        serialize_to_vec(&fence.predicate).unwrap(),
        serialize_to_vec(&predicate).unwrap()
    );
    let update = doc! {"$inc":{"suggestion_completion_fence":1_i64}};
    assert_eq!(
        serialize_to_vec(&fence.update).unwrap(),
        serialize_to_vec(&update).unwrap()
    );

    assert_eq!(
        parent_fence_write(parent_fence_input(i64::MAX as u64 + 1, None)).err(),
        Some(ParentFenceRefusal::InvalidRevision)
    );
    assert_eq!(
        parent_fence_write(parent_fence_input(i64::MAX as u64, None)).err(),
        Some(ParentFenceRefusal::MissingGeneration)
    );
    let largest = parent_fence_write(parent_fence_input(i64::MAX as u64, Some(5))).unwrap();
    assert_eq!(
        largest.predicate.get_i64("record.revision").unwrap(),
        i64::MAX
    );
}

#[tokio::test]
async fn parent_fence_writes_once_on_the_original_session() {
    use cma_core_store::CoreStore;
    use mongodb::Client;

    let client = Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
    let core = CoreStore::new(client.database("suggestion_fixture"));
    let mut session = client.start_session().await.unwrap();
    let original_session = std::ptr::addr_of!(session);
    let mut writes = 0;
    let refused = core
        .fence_suggestion_parent(parent_fence_input(9, None), &mut session, |_, _, _| {
            writes += 1;
            Box::pin(async { Ok::<_, ParentFenceRefusal>(true) })
        })
        .await;
    assert_eq!(refused, Err(ParentFenceRefusal::MissingGeneration));
    assert_eq!(writes, 0);
    for applied in [false, true] {
        let result = core
            .fence_suggestion_parent(
                parent_fence_input(9, Some(5)),
                &mut session,
                |collection, session, fence| {
                    writes += 1;
                    assert_eq!(
                        collection.namespace().to_string(),
                        "suggestion_fixture.sandboxes"
                    );
                    assert_eq!(std::ptr::from_ref(session), original_session);
                    assert_eq!(fence.generation, 5);
                    assert_eq!(
                        fence.update,
                        doc! {"$inc":{"suggestion_completion_fence":1_i64}}
                    );
                    Box::pin(async move { Ok::<_, ParentFenceRefusal>(applied) })
                },
            )
            .await;
        assert_eq!(result, Ok(applied));
    }
    assert_eq!(writes, 2);
}

#[tokio::test]
async fn a_stored_suggestion_answers_only_its_own_turn() {
    use super::mongo_peer::{batch, Peer};
    use cma_core_store::{suggestions::document, CoreStore};
    use layer2_core::sandbox::AgentReadError;

    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let work = suggestion_work();
    let row = document(&work).unwrap();
    let other_turn = AnswerContext {
        turn_sequence: 2,
        ..work.scope
    };
    let mut inconsistent = row.clone();
    inconsistent.insert("owner", "another-subject");
    for (scope, rows, expected) in [
        (work.scope, vec![row.clone()], Ok(Some(work.clone()))),
        (work.scope, vec![], Ok(None)),
        (other_turn, vec![row], Err(AgentReadError::NotFound)),
        (
            work.scope,
            vec![inconsistent],
            Err(AgentReadError::Unavailable(
                "suggestion persistence unavailable".into(),
            )),
        ),
    ] {
        peer.plan([batch("agent_suggestions", rows)]);
        let actual = store
            .read_suggestion_work(&work.owner, &work.agent_id, &scope, &mut session)
            .await;
        assert_eq!(actual, expected);
        let commands = peer.commands();
        let [command] = commands.as_slice() else {
            panic!("expected one read, got {commands:?}");
        };
        assert_eq!(command.get_str("find").unwrap(), "agent_suggestions");
        assert_eq!(
            command.get_document("filter").unwrap(),
            &lookup_filter(&work.owner, &work.agent_id, &scope)
        );
        assert_eq!(command.get_document("lsid").unwrap(), &session_id);
    }
}

#[tokio::test]
async fn a_stored_suggestion_answers_only_the_requested_identity() {
    use super::mongo_peer::{batch, Peer};
    use cma_core_store::{
        suggestions::{decode, document},
        CoreStore,
    };
    use layer2_core::sandbox::{suggestions::SuggestionWork, AgentReadError};

    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let work = suggestion_work();
    let other_turn = AnswerContext {
        turn_sequence: 2,
        ..work.scope
    };
    let other_answer = AnswerContext {
        answer_sequence: 8,
        ..work.scope
    };
    for (field, changed) in [
        (
            "owner",
            SuggestionWork {
                owner: SubjectId::new("another-subject"),
                ..work.clone()
            },
        ),
        (
            "Agent",
            SuggestionWork {
                agent_id: AgentId("agt_other".into()),
                ..work.clone()
            },
        ),
        (
            "strategy",
            SuggestionWork {
                strategy_version: "another-strategy".into(),
                ..work.clone()
            },
        ),
        (
            "turn",
            SuggestionWork {
                scope: other_turn,
                ..work.clone()
            },
        ),
        (
            "answer",
            SuggestionWork {
                scope: other_answer,
                ..work.clone()
            },
        ),
    ] {
        let row = document(&changed).unwrap();
        assert_eq!(decode(&row).unwrap(), changed, "{field}");
        peer.plan([batch("agent_suggestions", [row])]);
        let result = store
            .read_suggestion_work(&work.owner, &work.agent_id, &work.scope, &mut session)
            .await;
        assert_eq!(result, Err(AgentReadError::NotFound), "{field}");
        let commands = peer.commands();
        let [command] = commands.as_slice() else {
            panic!("expected one read: {commands:?}");
        };
        assert_eq!(command.get_str("find").unwrap(), "agent_suggestions");
        assert_eq!(
            command.get_document("filter").unwrap(),
            &lookup_filter(&work.owner, &work.agent_id, &work.scope)
        );
        assert_eq!(command.get_document("lsid").unwrap(), &session_id);
    }
    peer.plan([batch("agent_suggestions", [document(&work).unwrap()])]);
    assert_eq!(
        store
            .read_suggestion_work(&work.owner, &work.agent_id, &work.scope, &mut session)
            .await
            .unwrap(),
        Some(work)
    );
}
