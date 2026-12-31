use cma_conversation_domain::title_fold::{
    first_title_row, fold_title_turn, title_start_row, TitleFirstMessage,
    TitlePurpose::{self, Setup, Task},
};
use cma_conversation_domain::title_transcript::TitleTranscriptEvent::{
    self, Assistant, Complete, Other, Owner, Start, Unsuccessful,
};

#[test]
fn the_first_completed_turn_keeps_its_latest_answer() {
    let turn = [
        Other,
        Start(1),
        Owner("owner"),
        Assistant("earlier"),
        Other,
        Assistant("latest"),
        Complete(1),
        Start(8),
    ];
    assert_eq!(fold_title_turn(&turn), Some((1, "owner", "latest")));
    assert_eq!(fold_title_turn(&turn[..6]), None);
    assert_eq!(fold_title_turn(&[]), None);
    let refused: [&[TitleTranscriptEvent<'_>]; 4] = [
        &[
            Start(1),
            Owner("owner"),
            Assistant("a"),
            Unsuccessful,
            Complete(1),
        ],
        &[
            Start(1),
            Owner("owner"),
            Owner("other"),
            Assistant("a"),
            Complete(1),
        ],
        &[
            Start(1),
            Start(2),
            Owner("owner"),
            Assistant("a"),
            Complete(2),
        ],
        &[Start(1), Owner("owner"), Assistant("a"), Complete(2)],
    ];
    for events in refused {
        assert_eq!(fold_title_turn(events), None);
    }
}

#[test]
fn a_title_starts_after_the_setup_turn() {
    let events = [Start(2), Other, Start(3), Start(4)];
    assert_eq!(first_title_row(&events, 2), Some(2));
    assert_eq!(first_title_row(&events, 0), Some(0));
    assert_eq!(first_title_row(&events, 4), None);
}

#[test]
fn only_a_setup_or_unknown_first_message_moves_the_start() {
    let events = [Start(2), Other, Start(3), Start(4)];
    let start = |purpose: Option<TitlePurpose>, turn: Option<u64>| {
        title_start_row(&events, Some(TitleFirstMessage { purpose, turn }))
    };
    assert_eq!(title_start_row(&events, None), Some(0));
    assert_eq!(title_start_row(&[], None), Some(0));
    for turn in [None, Some(2)] {
        assert_eq!(start(Some(Task), turn), Some(0));
    }
    for purpose in [Some(Setup), None] {
        assert_eq!(start(purpose, Some(2)), Some(2));
        assert_eq!(start(purpose, Some(4)), None);
        assert_eq!(start(purpose, None), None);
    }
}
