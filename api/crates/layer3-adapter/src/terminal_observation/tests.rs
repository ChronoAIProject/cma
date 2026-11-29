use super::*;
use crate::{
    PromptIdentity, PromptResponse, RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate,
    TurnStopReason,
};

#[test]
fn terminal_identity_survives_envelopes_and_separates_turns_and_cursors() {
    let prompt = PromptIdentity::new("synthetic conversation", 1, 7);
    let terminal = ConversationUpdate::TurnEndedForPrompt {
        prompt_id: prompt.clone(),
        response: PromptResponse::new(TurnStopReason::Cancelled),
    };
    let (sender, _receiver) = tokio::sync::mpsc::channel(1);
    let source = RuntimeOutputSource {
        stream_id: "synthetic stream".into(),
        cursor: 31,
        native_conversation_id: "synthetic conversation".into(),
        payload_sha256: String::new(),
    };
    let wrapped = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::new(
        ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(source, sender),
            update: Some(RuntimeOutputUpdate::new(terminal.clone(), true)),
        },
        true,
    ));
    let correlation = Correlation::terminal(&terminal).unwrap();
    assert_eq!(Correlation::terminal(&wrapped), Some(correlation));
    assert_eq!(
        Correlation::terminal(&terminal.without_prompt_evidence()),
        None
    );
    assert_ne!(
        Correlation::turn("agent", 7),
        Correlation::durable("agent", 7)
    );
    assert_ne!(Correlation::turn("agent", 7), Correlation::turn("agent", 8));
    assert!(!correlation.to_string().contains(prompt.as_str()));
}

#[test]
fn observation_is_default_off_and_bounds_duplicate_stages() {
    assert!(active().is_none());
    let observer = Observer::new("fixture");
    let key = Correlation::turn("synthetic agent", 7);
    for _ in 0..2 {
        observer.record(key, Stage::TerminalRecordStarted, Details::default());
    }
    assert_eq!(observer.stages.lock().unwrap().len(), 1);
    for turn in 0..MAX_STAGE_EVENTS + 3 {
        observer.record(
            Correlation::turn("synthetic agent", turn as u64),
            Stage::TerminalRecordStarted,
            Details::default(),
        );
    }
    assert_eq!(observer.stages.lock().unwrap().len(), MAX_STAGE_EVENTS);
}
