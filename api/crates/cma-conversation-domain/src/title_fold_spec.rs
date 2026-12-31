verus! {

pub enum TitleEventView {
    Start(u64),
    Owner(Seq<char>),
    Assistant(Seq<char>),
    Complete(u64),
    Unsuccessful,
    Other,
}

pub struct TitlePrefixView {
    pub turn: Option<u64>,
    pub owner: Option<Seq<char>>,
    pub assistant: Option<Seq<char>>,
}

pub enum TitleRowOutcome {
    Pending(TitlePrefixView),
    Finished((u64, Seq<char>, Seq<char>)),
    Invalid,
}

pub open spec fn empty_title_prefix() -> TitlePrefixView {
    TitlePrefixView { turn: None, owner: None, assistant: None }
}

pub open spec fn title_event_view(event: TitleTranscriptEvent) -> TitleEventView {
    match event {
        TitleTranscriptEvent::Start(turn) => TitleEventView::Start(turn),
        TitleTranscriptEvent::Owner(owner) => TitleEventView::Owner(owner@),
        TitleTranscriptEvent::Assistant(assistant) => TitleEventView::Assistant(assistant@),
        TitleTranscriptEvent::Complete(turn) => TitleEventView::Complete(turn),
        TitleTranscriptEvent::Unsuccessful => TitleEventView::Unsuccessful,
        TitleTranscriptEvent::Other => TitleEventView::Other,
    }
}

pub open spec fn title_prefix_view(prefix: TitleTranscriptPrefix) -> TitlePrefixView {
    TitlePrefixView {
        turn: prefix.turn,
        owner: match prefix.owner { Some(owner) => Some(owner@), None => None },
        assistant: match prefix.assistant { Some(assistant) => Some(assistant@), None => None },
    }
}

pub open spec fn evidence_view(result: Option<(u64, &str, &str)>)
    -> Option<(u64, Seq<char>, Seq<char>)>
{
    match result { Some((turn, owner, assistant)) => Some((turn, owner@, assistant@)), None => None }
}

pub open spec fn title_events(rows: Seq<TitleTranscriptEvent>) -> Seq<TitleEventView> {
    Seq::new(rows.len(), |index: int| title_event_view(rows[index]))
}

pub open spec fn title_row_outcome(prefix: TitlePrefixView, event: TitleEventView)
    -> TitleRowOutcome
{
    match (prefix.turn, prefix.owner, prefix.assistant, event) {
        (None, _, _, TitleEventView::Start(turn)) if turn != 0 =>
            TitleRowOutcome::Pending(TitlePrefixView { turn: Some(turn), ..prefix }),
        (Some(_), None, None, TitleEventView::Owner(owner)) =>
            TitleRowOutcome::Pending(TitlePrefixView { owner: Some(owner), ..prefix }),
        (Some(_), Some(_), _, TitleEventView::Assistant(assistant)) =>
            TitleRowOutcome::Pending(TitlePrefixView { assistant: Some(assistant), ..prefix }),
        (Some(start), Some(owner), Some(assistant), TitleEventView::Complete(turn)) if start == turn =>
            TitleRowOutcome::Finished((turn, owner, assistant)),
        (_, _, _, TitleEventView::Other) => TitleRowOutcome::Pending(prefix),
        _ => TitleRowOutcome::Invalid,
    }
}

pub open spec fn select_title_evidence(events: Seq<TitleEventView>, prefix: TitlePrefixView)
    -> Option<(u64, Seq<char>, Seq<char>)>
    decreases events.len(),
{
    if events.len() == 0 {
        None
    } else {
        match title_row_outcome(prefix, events[0]) {
            TitleRowOutcome::Pending(next) => select_title_evidence(events.skip(1), next),
            TitleRowOutcome::Finished(evidence) => Some(evidence),
            TitleRowOutcome::Invalid => None,
        }
    }
}

pub open spec fn title_fold_rule(events: Seq<TitleEventView>, result: Option<(u64, &str, &str)>) -> bool {
    evidence_view(result) == select_title_evidence(events, empty_title_prefix())
}

pub open spec fn title_start_after(event: TitleEventView, setup_turn: u64) -> bool {
    event matches TitleEventView::Start(turn) && turn > setup_turn
}

pub open spec fn first_title_row_rule(events: Seq<TitleEventView>, setup_turn: u64, result: Option<usize>) -> bool {
    let end = match result {
        Some(index) => index as int,
        None => events.len() as int,
    };
    &&& forall |i: int| 0 <= i < end ==> !title_start_after(#[trigger] events[i], setup_turn)
    &&& result.is_some() ==> 0 <= end < events.len() && title_start_after(events[end], setup_turn)
}

pub open spec fn title_start_rule(
    events: Seq<TitleEventView>, first: Option<TitleFirstMessage>, result: Option<usize>,
) -> bool {
    if first is None || first->0.purpose == Some(TitlePurpose::Task) {
        result == Some(0usize)
    } else if first->0.turn is None {
        result is None
    } else {
        first_title_row_rule(events, first->0.turn->0, result)
    }
}

}
