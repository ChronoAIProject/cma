//! Which published turn end settles a Stop, and which stored Stop it settles.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_commands::legacy_evidence::rules::{Delivery, DeliveryState};

/// The Agent before and after one publication, beside the Stop that it had sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublishedEnd {
    pub ready: bool,
    pub in_turn: bool,
    pub turn_before: Option<u64>,
    pub generation_before: Option<u64>,
    pub interrupt: bool,
    pub turn: u64,
    pub generation: u64,
}

// Rule — A publication can settle a Stop only when it left the Agent ready and closed the turn that the Stop was sent to, in the same runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(closes => ensures published_end_rule(end, closes)))]
pub fn publication_closes_stop(end: PublishedEnd) -> bool {
    end.ready
        && !end.in_turn
        && end.interrupt
        && match end.turn_before {
            Some(turn) => turn == end.turn,
            None => false,
        }
        && match end.generation_before {
            Some(generation) => generation == end.generation,
            None => false,
        }
}

// Rule — Only an entry that ends this very turn is its cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures turn_end_rule(ended, turn, ends)))]
pub fn entry_ends_turn(ended: Option<u64>, turn: u64) -> bool {
    match ended {
        Some(ended) => ended == turn,
        None => false,
    }
}

/// One entry of the publication with the delivery that it records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LoggedDelivery<'a> {
    pub sequence: u64,
    pub delivery: Option<Delivery<'a>>,
}

// Rule — A Stop that interrupted its turn must have been observed: an entry before the cutoff records the observed execution of this very Interrupt. When the turn completed on its own, the Stop must be written, because a pending write could still reach the next turn.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures final_stop_rule(completed, written, entries@, operation, cutoff, last)))]
pub fn stop_is_final(
    completed: Option<u64>,
    written: bool,
    entries: &[LoggedDelivery<'_>],
    operation: u64,
    cutoff: u64,
) -> bool {
    if completed.is_some() {
        return written;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(), completed is None,
            forall |i: int| 0 <= i < index ==> !#[trigger] observes_interrupt(entries@[i], operation, cutoff),
        decreases entries.len() - index
    ))]
    while index < entries.len() {
        let entry = entries[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            // Name this entry for the contract; what it says is decided below.
            assert(observes_interrupt(entries@[index as int], operation, cutoff)
                == observes_interrupt(entry, operation, cutoff));
        }
        if let Some(delivery) = entry.delivery {
            if entry.sequence < cutoff
                && delivery.operation == operation
                && delivery.kind == "interrupt"
                && matches!(delivery.state, DeliveryState::ExecutionObserved)
            {
                return true;
            }
        }
        index += 1;
    }
    false
}

// Rule — A published turn end settles the only stored Stop of its dispatch. A parked or rechecked one is left to its recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures eligible_stop_rule(several, recovery, parked, rechecked, eligible)))]
pub fn stop_is_eligible(several: bool, recovery: bool, parked: bool, rechecked: bool) -> bool {
    !several && (recovery || (!parked && !rechecked))
}

/// A stored Stop beside the Agent, dispatch and cutoff that would settle it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenStop<'a> {
    pub in_progress: bool,
    pub same_as_read: Option<bool>,
    /// The person who owns the Stop; an organization is no person.
    pub person: Option<&'a str>,
    pub agent_created_at: &'a str,
    pub fenced_at: &'a str,
    pub observed_at: Option<u64>,
}

// Rule — A Stop is settled only while it is in progress and unchanged since the recovery read it, for the person who owns the Agent, the Agent and the dispatch that it was sent with, at a cutoff after its last observation.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures open_stop_rule(stop, agent_owner, agent_created_at, fenced_at, cutoff, holds)))]
pub fn open_stop_holds(
    stop: OpenStop<'_>,
    agent_owner: &str,
    agent_created_at: &str,
    fenced_at: &str,
    cutoff: u64,
) -> bool {
    let unchanged = match stop.same_as_read {
        Some(same) => same,
        None => true,
    };
    let own = match stop.person {
        Some(person) => person == agent_owner,
        None => false,
    };
    let unseen = match stop.observed_at {
        Some(observed) => observed < cutoff,
        None => true,
    };
    stop.in_progress
        && unchanged
        && own
        && stop.agent_created_at == agent_created_at
        && stop.fenced_at == fenced_at
        && unseen
}

/// Where and when one command was sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SentCommand {
    pub generation: u64,
    pub sequence: u64,
}

// Rule — The stopped message must have been sent to the runtime of the Stop, before the Stop. It must still run; only a recovery accepts one that completed on its own.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures stopped_message_rule(ended, completed, recovery, message, stop, holds)))]
pub fn stopped_message_holds(
    ended: bool,
    completed: bool,
    recovery: bool,
    message: Option<SentCommand>,
    stop: SentCommand,
) -> bool {
    (!ended || (recovery && completed))
        && match message {
            Some(message) => {
                message.generation == stop.generation && message.sequence < stop.sequence
            }
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopEnd {
    /// End the Stop alone; its message keeps its own end and budget.
    Missed,
    /// End the Stop together with the message that it stopped.
    Cancelled,
}

// Rule — A Stop whose turn completed on its own has missed it and leaves the message untouched. Only an interrupted turn cancels the message with its Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures stop_end_rule(completed, end)))]
pub fn stop_end(completed: Option<u64>) -> StopEnd {
    match completed {
        Some(_) => StopEnd::Missed,
        None => StopEnd::Cancelled,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissedStop {
    FenceParent,
    Write,
    Conflict,
}

// Rule — A recovery must hold the Agent and its Sandbox before it ends a missed Stop. A publication already holds them.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures missed_stop_rule(recovery, held, step)))]
pub fn missed_stop_step(recovery: bool, held: Option<bool>) -> MissedStop {
    match (recovery, held) {
        (false, _) | (true, Some(true)) => MissedStop::Write,
        (true, None) => MissedStop::FenceParent,
        (true, Some(false)) => MissedStop::Conflict,
    }
}
