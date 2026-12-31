use cma_conversation_domain::title_custody::{
    title_candidate, title_claim_plan, title_completion_plan, title_effect_live,
    title_effect_permits, title_effect_unknown, title_effect_write, title_search, valid_title_page,
    HeldTitle, LiveTitleClaim, TitleClaimPlan, TitleCompletion, TitleCompletionPlan,
    TitleEffectHold, TitleEffectWrite, TitleSearch, TitleWork,
};

const EFFECTS: [TitleEffectHold; 5] = [
    TitleEffectHold::Untracked,
    TitleEffectHold::Ready,
    TitleEffectHold::Unknown,
    TitleEffectHold::Unresolved,
    TitleEffectHold::Accepted,
];
const OPEN: TitleWork = TitleWork {
    title: HeldTitle::Missing,
    effect: TitleEffectHold::Ready,
    transcript: true,
    settled: false,
    due: true,
    attempts: 0,
};

#[test]
fn an_unknown_effect_only_permits_the_fallback() {
    let unknown = EFFECTS.map(title_effect_unknown);
    assert_eq!(unknown, [false, false, true, true, false]);
    let own = EFFECTS.map(|effect| title_effect_permits(effect, true, false, true));
    assert_eq!(own, [true, false, false, false, true]);
    let other = EFFECTS.map(|effect| title_effect_permits(effect, true, false, false));
    assert_eq!(other, [true, false, false, false, false]);
    let fallback = EFFECTS.map(|effect| title_effect_permits(effect, false, true, false));
    assert_eq!(fallback, [true, true, true, true, false]);
}

#[test]
fn candidates_have_a_finished_turn_and_open_work() {
    let titled = |title| {
        EFFECTS.map(|effect| {
            title_candidate(TitleWork {
                title,
                effect,
                ..OPEN
            })
        })
    };
    assert_eq!(titled(HeldTitle::Missing), [true; 5]);
    assert_eq!(
        titled(HeldTitle::Fallback),
        [true, true, false, false, true]
    );
    assert_eq!(titled(HeldTitle::Final), [false; 5]);
    for closed in [
        TitleWork {
            transcript: false,
            ..OPEN
        },
        TitleWork {
            settled: true,
            ..OPEN
        },
        TitleWork { due: false, ..OPEN },
    ] {
        assert!(!title_candidate(closed));
    }
}

#[test]
fn one_live_claim_holds_title_authority() {
    use TitleClaimPlan::{FallbackOnly, Generate, Refuse, Replay};
    let plan = |work| title_claim_plan(work, LiveTitleClaim::None, 3);
    assert_eq!(title_claim_plan(OPEN, LiveTitleClaim::Same, 3), Replay);
    assert_eq!(title_claim_plan(OPEN, LiveTitleClaim::Other, 3), Refuse);
    for (attempts, expected) in [
        (0, Generate { attempts: 1 }),
        (2, Generate { attempts: 3 }),
        (3, FallbackOnly),
        (u32::MAX, FallbackOnly),
    ] {
        assert_eq!(plan(TitleWork { attempts, ..OPEN }), expected);
    }
    for closed in [
        TitleWork {
            title: HeldTitle::Final,
            ..OPEN
        },
        TitleWork {
            transcript: false,
            ..OPEN
        },
        TitleWork {
            settled: true,
            ..OPEN
        },
        TitleWork { due: false, ..OPEN },
    ] {
        assert_eq!(plan(closed), Refuse);
    }
    for effect in [TitleEffectHold::Unknown, TitleEffectHold::Unresolved] {
        assert_eq!(plan(TitleWork { effect, ..OPEN }), FallbackOnly);
        assert_eq!(
            plan(TitleWork {
                effect,
                title: HeldTitle::Fallback,
                ..OPEN
            }),
            Refuse
        );
    }
    let accepted = TitleWork {
        effect: TitleEffectHold::Accepted,
        title: HeldTitle::Fallback,
        settled: true,
        due: false,
        attempts: 3,
        ..OPEN
    };
    assert_eq!(plan(accepted), Generate { attempts: 3 });
}

#[test]
fn only_the_held_claim_stores_a_permitted_title() {
    use TitleCompletionPlan::{Refuse, Replay, Store};
    let generated = TitleCompletion {
        title: HeldTitle::Fallback,
        effect: TitleEffectHold::Accepted,
        completed: false,
        held: true,
        claim_expired: false,
        claim_generates: true,
        claim_terminal: false,
        generated: true,
        fallback: false,
        same_title: true,
    };
    let fallback = TitleCompletion {
        effect: TitleEffectHold::Unresolved,
        claim_generates: false,
        generated: false,
        fallback: true,
        same_title: false,
        ..generated
    };
    assert_eq!(title_completion_plan(generated), Store { settled: true });
    assert_eq!(title_completion_plan(fallback), Store { settled: false });
    assert_eq!(
        title_completion_plan(TitleCompletion {
            claim_terminal: true,
            ..fallback
        }),
        Store { settled: true }
    );
    for repeated in [HeldTitle::Fallback, HeldTitle::Final] {
        assert_eq!(
            title_completion_plan(TitleCompletion {
                title: repeated,
                completed: true,
                held: false,
                ..generated
            }),
            Replay
        );
    }
    for refused in [
        TitleCompletion {
            title: HeldTitle::Final,
            ..generated
        },
        TitleCompletion {
            held: false,
            ..generated
        },
        TitleCompletion {
            claim_expired: true,
            ..generated
        },
        TitleCompletion {
            same_title: false,
            ..generated
        },
        TitleCompletion {
            effect: TitleEffectHold::Untracked,
            claim_generates: false,
            ..generated
        },
        TitleCompletion {
            claim_generates: true,
            ..fallback
        },
    ] {
        assert_eq!(title_completion_plan(refused), Refuse);
    }
    let untracked = TitleCompletion {
        effect: TitleEffectHold::Untracked,
        claim_expired: true,
        ..generated
    };
    assert_eq!(title_completion_plan(untracked), Store { settled: true });
}

#[test]
fn an_effect_is_retained_once_for_its_intent() {
    use TitleEffectWrite::{Refuse, Replay, Retain};
    assert!(title_effect_live(true, true, false, HeldTitle::Missing));
    assert!(title_effect_live(true, true, false, HeldTitle::Fallback));
    assert!(!title_effect_live(true, true, false, HeldTitle::Final));
    assert!(!title_effect_live(false, true, false, HeldTitle::Missing));
    assert!(!title_effect_live(true, false, false, HeldTitle::Missing));
    assert!(!title_effect_live(true, true, true, HeldTitle::Missing));

    let begin =
        |same, live| EFFECTS.map(|effect| title_effect_write(effect, same, false, false, live));
    assert_eq!(begin(true, true), [Refuse, Retain, Refuse, Retain, Refuse]);
    assert_eq!(begin(false, true), [Refuse, Retain, Refuse, Refuse, Refuse]);
    assert_eq!(begin(true, false), [Refuse; 5]);
    let accept = |same_title, live| {
        EFFECTS.map(|effect| title_effect_write(effect, true, true, same_title, live))
    };
    assert_eq!(
        accept(false, true),
        [Refuse, Refuse, Refuse, Retain, Refuse]
    );
    assert_eq!(
        accept(true, false),
        [Refuse, Refuse, Refuse, Refuse, Replay]
    );
    assert_eq!(
        title_effect_write(TitleEffectHold::Accepted, false, true, true, true),
        Refuse
    );
}

#[test]
fn the_setup_turn_never_names_the_agent() {
    assert_eq!(title_search(false, None), TitleSearch::WholeLog);
    assert_eq!(title_search(false, Some(7)), TitleSearch::WholeLog);
    assert_eq!(title_search(true, Some(7)), TitleSearch::AfterTurn(7));
    assert_eq!(title_search(true, None), TitleSearch::NotYet);
}

#[test]
fn a_title_page_is_bounded() {
    assert!(valid_title_page(1, 200, false));
    assert!(valid_title_page(200, 200, false));
    assert!(!valid_title_page(0, 200, false));
    assert!(!valid_title_page(201, 200, false));
    assert!(!valid_title_page(1, 200, true));
}
