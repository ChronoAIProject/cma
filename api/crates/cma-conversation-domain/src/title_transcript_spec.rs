verus! {

pub open spec fn same_title_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn title_transcript_step_rule(prefix: TitleTranscriptPrefix, event: TitleTranscriptEvent, result: TitleTranscriptStep) -> bool {
    match result {
        TitleTranscriptStep::Continue(next) => match event {
            TitleTranscriptEvent::Start(turn) => prefix.turn is None && turn > 0
                && next.turn == Some(turn) && same_title_text(next.owner, prefix.owner)
                && same_title_text(next.assistant, prefix.assistant),
            TitleTranscriptEvent::Owner(owner) => prefix.turn is Some && prefix.owner is None && prefix.assistant is None
                && next.turn == prefix.turn && same_title_text(next.owner, Some(owner)) && next.assistant is None,
            TitleTranscriptEvent::Assistant(assistant) => prefix.turn is Some && prefix.owner is Some
                && next.turn == prefix.turn && same_title_text(next.owner, prefix.owner)
                && same_title_text(next.assistant, Some(assistant)),
            TitleTranscriptEvent::Other => next.turn == prefix.turn && same_title_text(next.owner, prefix.owner)
                && same_title_text(next.assistant, prefix.assistant),
            _ => false,
        },
        TitleTranscriptStep::Complete { turn, owner, assistant } =>
            (event matches TitleTranscriptEvent::Complete(named) && named == turn) && prefix.turn == Some(turn)
                && same_title_text(prefix.owner, Some(owner)) && same_title_text(prefix.assistant, Some(assistant)),
        TitleTranscriptStep::Refuse => match event {
            TitleTranscriptEvent::Start(turn) => prefix.turn is Some || turn == 0,
            TitleTranscriptEvent::Owner(_) => prefix.turn is None || prefix.owner is Some || prefix.assistant is Some,
            TitleTranscriptEvent::Assistant(_) => prefix.turn is None || prefix.owner is None,
            TitleTranscriptEvent::Complete(turn) => prefix.turn != Some(turn) || prefix.owner is None || prefix.assistant is None,
            TitleTranscriptEvent::Unsuccessful => true,
            TitleTranscriptEvent::Other => false,
        },
    }
}

}
