use cma_conversation_domain::title_transcript::{
    title_transcript_step, TitleTranscriptEvent, TitleTranscriptPrefix, TitleTranscriptStep,
};

#[test]
fn title_transcript_requires_owner_and_latest_assistant_on_exact_completed_turn() {
    use TitleTranscriptEvent::{Assistant, Complete, Other, Owner, Start, Unsuccessful};
    use TitleTranscriptStep::{Continue, Refuse};

    let mut prefix = TitleTranscriptPrefix::default();
    for event in [Owner("before"), Assistant("before"), Start(0), Complete(3)] {
        assert!(matches!(title_transcript_step(prefix, event), Refuse));
    }
    for event in [
        Other,
        Start(3),
        Owner("owner"),
        Assistant("old"),
        Other,
        Assistant("new"),
    ] {
        let Continue(next) = title_transcript_step(prefix, event) else {
            panic!("valid prefix was refused");
        };
        prefix = next;
    }
    for event in [Start(4), Owner("other"), Complete(4), Unsuccessful] {
        assert!(matches!(title_transcript_step(prefix, event), Refuse));
    }
    assert!(matches!(
        title_transcript_step(prefix, Complete(3)),
        TitleTranscriptStep::Complete {
            turn: 3,
            owner: "owner",
            assistant: "new"
        }
    ));
}
