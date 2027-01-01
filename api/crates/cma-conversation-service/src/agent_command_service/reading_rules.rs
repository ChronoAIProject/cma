//! Whose receipt or response a reader may see, and what it shows.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reading_rules_spec.rs");

use super::admission_rules::{same_owner, Owner, Work};
use crate::agent_command_worker::waiting_rules::WorkState;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    Human {
        subject: &'a str,
    },
    Api {
        subject: &'a str,
        delegation: Option<&'a str>,
    },
    Trigger {
        subject: &'a str,
        launch: &'a str,
    },
    Channel {
        bridge: &'a str,
        grant: &'a str,
        platform: &'a str,
        chat: &'a str,
        sender: &'a str,
    },
}

// Rule — Two actors are the same only with the same kind and the same value in every field.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_actor_rule(left, right, same)))]
pub fn same_actor(left: Actor<'_>, right: Actor<'_>) -> bool {
    match (left, right) {
        (Actor::Human { subject: left }, Actor::Human { subject: right }) => left == right,
        (
            Actor::Api {
                subject: left,
                delegation: left_delegation,
            },
            Actor::Api {
                subject: right,
                delegation: right_delegation,
            },
        ) => {
            let same_delegation = match (left_delegation, right_delegation) {
                (Some(left), Some(right)) => left == right,
                (None, None) => true,
                _ => false,
            };
            left == right && same_delegation
        }
        (
            Actor::Trigger {
                subject: left,
                launch: left_launch,
            },
            Actor::Trigger {
                subject: right,
                launch: right_launch,
            },
        ) => left == right && left_launch == right_launch,
        (
            Actor::Channel {
                bridge: left_bridge,
                grant: left_grant,
                platform: left_platform,
                chat: left_chat,
                sender: left_sender,
            },
            Actor::Channel {
                bridge: right_bridge,
                grant: right_grant,
                platform: right_platform,
                chat: right_chat,
                sender: right_sender,
            },
        ) => {
            left_bridge == right_bridge
                && left_grant == right_grant
                && left_platform == right_platform
                && left_chat == right_chat
                && left_sender == right_sender
        }
        _ => false,
    }
}

/// The Agent of a record and the owner it was written for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Holder<'a> {
    pub agent: &'a str,
    pub owner: Owner<'a>,
}

// Rule — A record belongs to a reader only with the same Agent and the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_holder_rule(saved, asked, same)))]
pub fn same_holder(saved: Holder<'_>, asked: Holder<'_>) -> bool {
    saved.agent == asked.agent && same_owner(saved.owner, asked.owner)
}

// Rule — An Agent is the observed one only while it exists with the same creation time.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_agent_creation_rule(current, observed, same)))]
pub fn same_agent_creation(current: Option<&str>, observed: &str) -> bool {
    match current {
        Some(current) => current == observed,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    pub scope: &'a str,
    pub digest: &'a str,
}

// Rule — A receipt answers only the exact scope and key that were asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_key_rule(saved, asked, same)))]
pub fn same_key(saved: Key<'_>, asked: Key<'_>) -> bool {
    saved.scope == asked.scope && saved.digest == asked.digest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReceiptHolder<'a> {
    pub holder: Holder<'a>,
    pub actor: Actor<'a>,
    pub agent_created_at: &'a str,
}

// Rule — A control receipt is shown only to the actor that wrote it, for the same owner and for the same Agent since its creation.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_receipt_holder_rule(saved, asked, same)))]
pub fn same_receipt_holder(saved: ReceiptHolder<'_>, asked: ReceiptHolder<'_>) -> bool {
    same_holder(saved.holder, asked.holder)
        && same_actor(saved.actor, asked.actor)
        && saved.agent_created_at == asked.agent_created_at
}

// Rule — Only the receipt of a Stop is read by its key.
#[cfg_attr(verus_keep_ghost, verus_spec(readable => ensures readable_receipt_rule(work, readable)))]
pub fn readable_receipt(work: Work) -> bool {
    matches!(work, Work::Interrupt)
}

// Rule — A key that was used for another intent is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_intent_rule(saved, asked, same)))]
pub fn same_intent(saved: &str, asked: &str) -> bool {
    saved == asked
}

// Rule — A command admitted before the Agent was created belongs to an earlier Agent of the same name. The times are in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(earlier => ensures admitted_before_agent_rule(admitted, created, earlier)))]
pub fn admitted_before_agent(admitted: i128, created: i128) -> bool {
    admitted < created
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Response<'a> {
    pub id: Option<&'a str>,
    pub holder: Holder<'a>,
    pub work: Work,
}

// Rule — A record answers for a response only when it names that response.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures named_response_rule(saved, asked, named)))]
pub fn named_response(saved: Option<&str>, asked: &str) -> bool {
    match saved {
        Some(saved) => saved == asked,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadAnswer {
    /// The record names another response.
    Damaged,
    /// The record belongs to another Agent or another owner.
    Concealed,
    /// The owner of the observed Agent is not known.
    Unscoped,
    Readable,
}

// Rule — A record of another response is damaged before its holder is looked at. A record of another holder is concealed before its command is looked at.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures read_answer_rule(saved, asked, agent, owner, answer)))]
pub fn read_answer(
    saved: Response<'_>,
    asked: &str,
    agent: &str,
    owner: Option<Owner<'_>>,
) -> ReadAnswer {
    if !named_response(saved.id, asked) {
        return ReadAnswer::Damaged;
    }
    if saved.holder.agent != agent {
        return ReadAnswer::Concealed;
    }
    match owner {
        None => ReadAnswer::Unscoped,
        Some(owner) if !same_owner(saved.holder.owner, owner) => ReadAnswer::Concealed,
        Some(_) if matches!(saved.work, Work::Message) => ReadAnswer::Readable,
        Some(_) => ReadAnswer::Damaged,
    }
}

// Rule — Controls are shown only for a message of the same holder that names the response.
#[cfg_attr(verus_keep_ghost, verus_spec(controlled => ensures controlled_response_rule(saved, asked, holder, controlled)))]
pub fn controlled_response(saved: Response<'_>, asked: &str, holder: Holder<'_>) -> bool {
    same_holder(saved.holder, holder)
        && named_response(saved.id, asked)
        && matches!(saved.work, Work::Message)
}

// Rule — The metadata of a response is shown only to its personal owner and to a binding.
#[cfg_attr(verus_keep_ghost, verus_spec(shown => ensures shows_metadata_rule(personal, binding, shown)))]
pub fn shows_metadata(personal: bool, binding: Option<u64>) -> bool {
    personal || binding.is_some()
}

// Rule — A personal owner is a person and the caller itself.
#[cfg_attr(verus_keep_ghost, verus_spec(personal => ensures personal_owner_rule(owner, caller, personal)))]
pub fn personal_owner(owner: Owner<'_>, caller: &str) -> bool {
    owner.person && owner.subject == caller
}

// Rule — A command status shows a required review only to the personal owner.
#[cfg_attr(verus_keep_ghost, verus_spec(shown => ensures shows_review_rule(required, owner, caller, shown)))]
pub fn shows_review(required: bool, owner: Owner<'_>, caller: &str) -> bool {
    required && personal_owner(owner, caller)
}

// Rule — A review page has at least one item, at most the given number, and starts at a position that the store can hold.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures review_page_rule(after, limit, most, valid)))]
pub fn review_page(after: u64, limit: usize, most: usize) -> bool {
    limit >= 1 && limit <= most && after <= 9_223_372_036_854_775_807
}

// Rule — A review names a dispatched command of the same holder that has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures review_item_rule(saved, asked, state, dispatched, valid)))]
pub fn review_item(
    saved: Holder<'_>,
    asked: Holder<'_>,
    state: WorkState,
    dispatched: bool,
) -> bool {
    dispatched && !matches!(state, WorkState::Ended) && same_holder(saved, asked)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadKey<'a> {
    pub digest: &'a str,
    pub target_turn: Option<u64>,
}

// Rule — A second read of one command finds the same key and the same target turn.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_read_rule(first, second, same)))]
pub fn same_read(first: ReadKey<'_>, second: ReadKey<'_>) -> bool {
    let same_turn = match (first.target_turn, second.target_turn) {
        (Some(first), Some(second)) => first == second,
        (None, None) => true,
        _ => false,
    };
    first.digest == second.digest && same_turn
}

// Rule — The source of a response is compared only before a replay, and only when no review is required yet.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures asks_source_rule(required, before_replay, asks)))]
pub fn asks_source(required: bool, before_replay: bool) -> bool {
    before_replay && !required
}

// Rule — A response needs a review when one was required or when its source has changed.
#[cfg_attr(verus_keep_ghost, verus_spec(review => ensures response_review_rule(required, same_source, review)))]
pub fn response_review(required: bool, same_source: Option<bool>) -> bool {
    match same_source {
        Some(same_source) => required || !same_source,
        None => required,
    }
}

// Rule — One receipt snapshot serves only the personal owner outside a shared stream and not before a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(snapshot => ensures reads_snapshot_rule(personal, shared_stream, before_replay, snapshot)))]
pub fn reads_snapshot(personal: bool, shared_stream: bool, before_replay: bool) -> bool {
    personal && !shared_stream && !before_replay
}
