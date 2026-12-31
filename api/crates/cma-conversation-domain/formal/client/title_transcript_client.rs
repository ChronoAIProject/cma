use cma_conversation_domain::title_transcript::{
    title_transcript_step, TitleTranscriptEvent, TitleTranscriptPrefix, TitleTranscriptStep,
};
use vstd::prelude::*;

verus! {

pub fn check_title_transcript_step(prefix: TitleTranscriptPrefix, event: TitleTranscriptEvent) {
    let actual = title_transcript_step(prefix, event);
    let before = TitleTranscriptPrefix { turn: Some(3), owner: Some("owner"), assistant: Some("old") };
    let next = title_transcript_step(before, TitleTranscriptEvent::Assistant("new"));
    let complete = title_transcript_step(before, TitleTranscriptEvent::Complete(3));
    let foreign = title_transcript_step(before, TitleTranscriptEvent::Complete(4));
    let repeated_owner = title_transcript_step(before, TitleTranscriptEvent::Owner("other"));
    let unsuccessful = title_transcript_step(before, TitleTranscriptEvent::Unsuccessful);
    proof! { reveal_strlit("old"); reveal_strlit("new"); }
    assert(next matches TitleTranscriptStep::Continue(state) && state.assistant matches Some(text) && text@ == "new"@); // checks title_transcript_step_rule with title_transcript_client::check_title_transcript_step in title_transcript::title_transcript_requires_owner_and_latest_assistant_on_exact_completed_turn
    assert(complete matches TitleTranscriptStep::Complete { turn: 3, owner, assistant }
        && owner@ == "owner"@ && assistant@ == "old"@);
    assert(foreign is Refuse && repeated_owner is Refuse && unsuccessful is Refuse);
    assert(actual matches TitleTranscriptStep::Complete { turn, .. } ==> prefix.turn == Some(turn));
}

}
