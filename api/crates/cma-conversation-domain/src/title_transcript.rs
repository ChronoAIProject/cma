//! Reconstruct title input from the first completed retained turn.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_transcript_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct TitleTranscriptPrefix<'a> {
    pub turn: Option<u64>,
    pub owner: Option<&'a str>,
    pub assistant: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleTranscriptEvent<'a> {
    Start(u64),
    Owner(&'a str),
    Assistant(&'a str),
    Complete(u64),
    Unsuccessful,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleTranscriptStep<'a> {
    Continue(TitleTranscriptPrefix<'a>),
    Complete {
        turn: u64,
        owner: &'a str,
        assistant: &'a str,
    },
    Refuse,
}

// Rule — Keep the original owner and latest assistant text, and finish only on the same completed turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures title_transcript_step_rule(prefix, event, result),
))]
pub fn title_transcript_step<'a>(
    prefix: TitleTranscriptPrefix<'a>,
    event: TitleTranscriptEvent<'a>,
) -> TitleTranscriptStep<'a> {
    match event {
        TitleTranscriptEvent::Start(turn) if prefix.turn.is_none() && turn > 0 => {
            TitleTranscriptStep::Continue(TitleTranscriptPrefix {
                turn: Some(turn),
                ..prefix
            })
        }
        TitleTranscriptEvent::Owner(owner)
            if prefix.turn.is_some() && prefix.owner.is_none() && prefix.assistant.is_none() =>
        {
            TitleTranscriptStep::Continue(TitleTranscriptPrefix {
                owner: Some(owner),
                ..prefix
            })
        }
        TitleTranscriptEvent::Assistant(assistant)
            if prefix.turn.is_some() && prefix.owner.is_some() =>
        {
            TitleTranscriptStep::Continue(TitleTranscriptPrefix {
                assistant: Some(assistant),
                ..prefix
            })
        }
        TitleTranscriptEvent::Complete(turn) => match (prefix.turn, prefix.owner, prefix.assistant)
        {
            (Some(start), Some(owner), Some(assistant)) if turn == start => {
                TitleTranscriptStep::Complete {
                    turn,
                    owner,
                    assistant,
                }
            }
            _ => TitleTranscriptStep::Refuse,
        },
        TitleTranscriptEvent::Other => TitleTranscriptStep::Continue(prefix),
        _ => TitleTranscriptStep::Refuse,
    }
}
