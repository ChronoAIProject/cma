use cma_sandbox_domain::suggestion::{SuggestionResult::*, SuggestionStep::*, *};

const WAITING: SuggestionClaim = SuggestionClaim {
    state: SuggestionState::Pending,
    deadline_ms: None,
    created_at_ms: 1_000,
    current: true,
    supported: true,
};

#[test]
fn a_suggestion_is_generated_once_while_it_is_fresh() {
    for now in [0, 1_000, 121_000] {
        assert_eq!(suggestion_claim(WAITING, now), Generate, "{now}");
    }
    assert_eq!(suggestion_claim(WAITING, 121_001), Expire);
    let passed = SuggestionClaim {
        current: false,
        ..WAITING
    };
    assert_eq!(suggestion_claim(passed, 1_000), Expire);
    let other = SuggestionClaim {
        supported: false,
        ..WAITING
    };
    assert_eq!(suggestion_claim(other, 1_000), Expire);

    let held = SuggestionClaim {
        state: SuggestionState::Running,
        deadline_ms: Some(5_000),
        ..WAITING
    };
    assert_eq!(suggestion_claim(held, 4_999), Keep);
    assert_eq!(suggestion_claim(held, 5_000), Interrupt);
    let unbounded = SuggestionClaim {
        deadline_ms: None,
        ..held
    };
    assert_eq!(suggestion_claim(unbounded, u64::MAX), Keep);
    let settled = SuggestionClaim {
        state: SuggestionState::Settled,
        ..held
    };
    assert_eq!(suggestion_claim(settled, 5_000), Keep);
}

#[test]
fn only_a_finished_suggestion_to_the_last_answer_shows_replies() {
    assert_eq!(suggestion_result(false, true), Expired);
    assert_eq!(suggestion_result(false, false), Expired);
    assert_eq!(suggestion_result(true, false), WithoutReplies);
    assert_eq!(suggestion_result(true, true), WithReplies);
}
