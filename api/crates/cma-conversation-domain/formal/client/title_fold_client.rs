use cma_conversation_domain::title_fold::{
    empty_title_prefix, first_title_row, fold_title_turn, select_title_evidence, title_events, title_start_row, TitleEventView,
    TitleFirstMessage, TitlePurpose,
};
use cma_conversation_domain::title_transcript::TitleTranscriptEvent;
use vstd::prelude::*;

verus! {

pub fn check_title_fold() {
    let good = [
        TitleTranscriptEvent::Start(1), TitleTranscriptEvent::Owner("owner"),
        TitleTranscriptEvent::Assistant("earlier"), TitleTranscriptEvent::Other,
        TitleTranscriptEvent::Assistant("latest"), TitleTranscriptEvent::Complete(1),
        TitleTranscriptEvent::Unsuccessful,
    ];
    let bad = [
        TitleTranscriptEvent::Start(1), TitleTranscriptEvent::Owner("owner"),
        TitleTranscriptEvent::Assistant("latest"), TitleTranscriptEvent::Unsuccessful,
        TitleTranscriptEvent::Complete(1),
    ];
    let good_slice: &[TitleTranscriptEvent] = &good;
    let bad_slice: &[TitleTranscriptEvent] = &bad;
    let complete = fold_title_turn(good_slice);
    let refused = fold_title_turn(bad_slice);
    proof {
        assert(title_events(good_slice@) =~= seq![TitleEventView::Start(1),
            TitleEventView::Owner("owner"@), TitleEventView::Assistant("earlier"@), TitleEventView::Other,
            TitleEventView::Assistant("latest"@), TitleEventView::Complete(1), TitleEventView::Unsuccessful]);
        assert(title_events(bad_slice@) =~= seq![TitleEventView::Start(1),
            TitleEventView::Owner("owner"@), TitleEventView::Assistant("latest"@),
            TitleEventView::Unsuccessful, TitleEventView::Complete(1)]);
        reveal_with_fuel(select_title_evidence, 8);
        assert(select_title_evidence(title_events(good_slice@), empty_title_prefix())
            == Some((1u64, "owner"@, "latest"@)));
        assert(select_title_evidence(title_events(bad_slice@), empty_title_prefix()) is None);
    }
    assert((complete matches Some((1, owner, assistant)) && owner@ == "owner"@ && assistant@ == "latest"@) && refused is None); // checks title_fold_rule with title_fold_client::check_title_fold in title_fold::the_first_completed_turn_keeps_its_latest_answer
}

pub fn check_first_title_row() {
    let rows = [TitleTranscriptEvent::Start(2), TitleTranscriptEvent::Other,
        TitleTranscriptEvent::Start(3), TitleTranscriptEvent::Start(4)];
    let slice: &[TitleTranscriptEvent] = &rows;
    let after_setup = first_title_row(slice, 2);
    let exhausted = first_title_row(slice, 4);
    proof {
        assert(title_events(slice@) =~= seq![TitleEventView::Start(2), TitleEventView::Other,
            TitleEventView::Start(3), TitleEventView::Start(4)]);
    }
    assert(after_setup == Some(2usize) && exhausted is None); // checks first_title_row_rule with title_fold_client::check_first_title_row in title_fold::a_title_starts_after_the_setup_turn
}

pub fn check_title_start() {
    let rows = [TitleTranscriptEvent::Start(2), TitleTranscriptEvent::Other, TitleTranscriptEvent::Start(3)];
    let slice: &[TitleTranscriptEvent] = &rows;
    let setup = TitleFirstMessage { purpose: Some(TitlePurpose::Setup), turn: Some(2) };
    let absent = title_start_row(slice, None);
    let task = title_start_row(slice, Some(TitleFirstMessage { purpose: Some(TitlePurpose::Task), ..setup }));
    let after = title_start_row(slice, Some(setup));
    let legacy = title_start_row(slice, Some(TitleFirstMessage { purpose: None, ..setup }));
    let unplaced = title_start_row(slice, Some(TitleFirstMessage { turn: None, ..setup }));
    let unknown = title_start_row(slice, Some(TitleFirstMessage { purpose: None, turn: None }));
    proof {
        assert(title_events(slice@) =~= seq![TitleEventView::Start(2), TitleEventView::Other, TitleEventView::Start(3)]);
    }
    assert(absent == Some(0usize) && task == Some(0usize) && after == Some(2usize) && legacy == Some(2usize) && unplaced is None && unknown is None); // checks title_start_rule with title_fold_client::check_title_start in title_fold::only_a_setup_or_unknown_first_message_moves_the_start
}

}
