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
