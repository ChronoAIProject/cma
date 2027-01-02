//! Pure Agent conversation rules.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod agent_output_index;
pub mod capture_advance;
pub mod capture_replay;
pub mod capture_window;
pub mod checkpoint;
pub mod checkpoint_output;
mod deliverable_status;
pub mod feedback;
pub mod message_checkpoint;
pub mod output_change_rules;
pub mod published_text;
pub mod queued_input_rules;
pub mod reopen_guard;
pub mod retained_queued_input;
pub mod retained_text;
pub mod title_fold;
pub mod title_transcript;
pub mod turn_fact_rules;

pub use deliverable_status::{deliverable_status_wire, DeliverableStatus};

use cma_types::{
    resource_access::{ResourceShare, ShareMode},
    SubjectId,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_spec.rs");

/// Rule — A share qualifies only when it is ViewWrite, its exact identity and revision were used for access, and the caller accepted its link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_write_link(view_write, share_id, revision, accepted_link, selected@, result)))]
pub fn is_attachment_write_link(
    view_write: bool,
    share_id: &str,
    revision: u64,
    accepted_link: bool,
    selected: &[(&str, u64)],
) -> bool {
    view_write
        && selected.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == (choice.0@ == share_id@ && choice.1 == revision)))]
            |choice| choice.0 == share_id && choice.1 == revision,
        )
        && accepted_link
}

/// Each tuple is one share's ViewWrite flag, ID, revision and accepted-link
/// membership for the caller. Selected pairs come from the access decision.
///
/// Rule — Upload requires ManageSharing authority or a qualifying link in the authorized snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_upload(owns_home, shares@, selected@, result)))]
pub fn allows_attachment_upload(
    owns_home: bool,
    shares: &[(bool, &str, u64, bool)],
    selected: &[(&str, u64)],
) -> bool {
    let linked_write = shares.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures attachment_write_link(share.0, share.1, share.2, share.3, selected@, result)))]
        |share| is_attachment_write_link(share.0, share.1, share.2, share.3, selected),
    );
    owns_home || linked_write
}

/// Rule — An upload needs owner authority or an accepted ViewWrite link at an exact selected revision anywhere in the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures snapshot_attachment_upload(owns_home, shares@, selected@, subject, allowed)))]
pub fn allows_snapshot_attachment_upload(
    owns_home: bool,
    shares: &[ResourceShare],
    selected: &[(String, u64)],
    subject: &SubjectId,
) -> bool {
    if owns_home {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= shares.len(),
            forall |i: int| 0 <= i < index ==> !snapshot_attachment_candidate(&(#[trigger] shares@[i]), selected@, subject),
        decreases shares.len() - index,
    ))]
    while index < shares.len() {
        let share = &shares[index];
        if matches!(share.mode, ShareMode::ViewWrite) {
            let revision_selected = selected.iter().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(exact: bool => ensures exact == (entry.0@ == share.id@ && entry.1 == share.revision)))]
                |entry| entry.0.as_str() == share.id.as_str() && entry.1 == share.revision,
            );
            if revision_selected {
                if let Some(link) = share.link.as_ref() {
                    let accepted = link.accepted_subjects.iter().any(
                        #[cfg_attr(verus_keep_ghost, verus_spec(exact: bool => ensures exact == (recipient.0@ == subject.0@)))]
                        |recipient| recipient.0.as_str() == subject.0.as_str(),
                    );
                    if accepted {
                        #[cfg(verus_keep_ghost)]
                        ::vstd::prelude::proof! {
                            assert(snapshot_attachment_candidate(&shares@[index as int], selected@, subject));
                        }
                        return true;
                    }
                }
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!snapshot_attachment_candidate(&shares@[index as int], selected@, subject));
        }
        index += 1;
    }
    false
}

#[cfg(verus_keep_ghost)]
include!("checkpoint_spec.rs");

/// The latest message tuple carries the Agent role, nonempty content flag and
/// message sequence. None refuses the transition. An accepted result carries
/// whether a gap turns completion into failure, and the optional (turn
/// sequence, answer sequence) pair.
///
/// Rule — Finish only the matching active owner turn. A gap makes completion fail. Only gap-free completion with a nonempty latest Agent message publishes an answer, using zero for an absent message sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_turn_result(sequence, active_turn, owner_seen, completed, gap_frames, latest_message, result)))]
pub fn checkpoint_turn_completion(
    sequence: u64,
    active_turn: Option<u64>,
    owner_seen: bool,
    completed: bool,
    gap_frames: u64,
    latest_message: (bool, bool, Option<u64>),
) -> Option<(bool, Option<(u64, u64)>)> {
    if !matches!(active_turn, Some(active) if active == sequence) || !owner_seen {
        return None;
    }
    let gap_failed = completed && gap_frames != 0;
    let (agent_message, nonempty, message_sequence) = latest_message;
    let answer = if completed && gap_frames == 0 && agent_message && nonempty {
        Some((sequence, message_sequence.unwrap_or(0)))
    } else {
        None
    };
    Some((gap_failed, answer))
}
