//! Select the first complete title turn from ordered log events.

use crate::title_transcript::{
    title_transcript_step, TitleTranscriptEvent, TitleTranscriptPrefix, TitleTranscriptStep,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_fold_spec.rs");

// Rule — Use the earliest decisive row. An invalid prefix refuses before any later completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures title_fold_rule(title_events(rows@), result),
))]
pub fn fold_title_turn<'a>(rows: &[TitleTranscriptEvent<'a>]) -> Option<(u64, &'a str, &'a str)> {
    let mut prefix = TitleTranscriptPrefix {
        turn: None,
        owner: None,
        assistant: None,
    };
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost events = title_events(rows@);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(events.skip(0) =~= events);
        assert(title_prefix_view(prefix) == empty_title_prefix());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows@.len(),
            events == title_events(rows@),
            select_title_evidence(events, empty_title_prefix())
                == select_title_evidence(events.skip(index as int), title_prefix_view(prefix)),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let event = rows[index];
        let step = title_transcript_step(prefix, event);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(events.skip(index as int)[0] == title_event_view(event));
            assert(events.skip(index as int).skip(1) =~= events.skip(index as int + 1));
            reveal_with_fuel(select_title_evidence, 2);
            assert(title_row_outcome(title_prefix_view(prefix), title_event_view(event)) ==
                match step {
                    TitleTranscriptStep::Continue(next) => TitleRowOutcome::Pending(title_prefix_view(next)),
                    TitleTranscriptStep::Complete { turn, owner, assistant } =>
                        TitleRowOutcome::Finished((turn, owner@, assistant@)),
                    TitleTranscriptStep::Refuse => TitleRowOutcome::Invalid,
                }) by {
                    match step {
                        TitleTranscriptStep::Continue(_) | TitleTranscriptStep::Refuse =>
                            { match event { _ => {} } },
                        TitleTranscriptStep::Complete { .. } => {},
                    }
                }
            assert(select_title_evidence(events.skip(index as int), title_prefix_view(prefix)) ==
                match step {
                    TitleTranscriptStep::Continue(next) =>
                        select_title_evidence(events.skip(index as int + 1), title_prefix_view(next)),
                    TitleTranscriptStep::Complete { turn, owner, assistant } =>
                        Some((turn, owner@, assistant@)),
                    TitleTranscriptStep::Refuse => None,
                });
        }
        match step {
            TitleTranscriptStep::Continue(next) => prefix = next,
            TitleTranscriptStep::Complete {
                turn,
                owner,
                assistant,
            } => {
                return Some((turn, owner, assistant));
            }
            TitleTranscriptStep::Refuse => return None,
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(events.skip(index as int) =~= Seq::empty());
        reveal_with_fuel(select_title_evidence, 1);
        assert(select_title_evidence(events.skip(index as int), title_prefix_view(prefix)) is None);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitlePurpose {
    Setup,
    Task,
}

/// The first message of an Agent. A legacy message has no purpose.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleFirstMessage {
    pub purpose: Option<TitlePurpose>,
    pub turn: Option<u64>,
}

// Rule — Without a first message, or when it was a task, a title begins with the first row. A setup or an unknown purpose begins after its turn, and without that turn there is no title.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures title_start_rule(title_events(rows@), first, result),
))]
pub fn title_start_row(
    rows: &[TitleTranscriptEvent<'_>],
    first: Option<TitleFirstMessage>,
) -> Option<usize> {
    let Some(first) = first else {
        return Some(0);
    };
    match (first.purpose, first.turn) {
        (Some(TitlePurpose::Task), _) => Some(0),
        (Some(TitlePurpose::Setup) | None, Some(turn)) => first_title_row(rows, turn),
        (Some(TitlePurpose::Setup) | None, None) => None,
    }
}

// Rule — After a setup turn, begin at the first original start row whose turn is strictly later.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures first_title_row_rule(title_events(rows@), setup_turn, result),
))]
pub fn first_title_row(rows: &[TitleTranscriptEvent<'_>], setup_turn: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows@.len(),
            forall |i: int| 0 <= i < index ==>
                !title_start_after(#[trigger] title_events(rows@)[i], setup_turn),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if let TitleTranscriptEvent::Start(turn) = rows[index] {
            if turn > setup_turn {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}
