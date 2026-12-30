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

#[test]
fn stored_document_keeps_answer_creation_and_deadline_distinct() {
    use cma_core_store::suggestions::{decode, document};
    use layer2_core::sandbox::suggestions::{
        SuggestionContext, SuggestionStatus, SuggestionWork, STRATEGY_VERSION,
    };
    use mongodb::bson::Bson;

    let mut work = SuggestionWork {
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
    };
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
