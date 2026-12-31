//! Decide when a checkpoint may be stored and what must be stored with it.
use crate::agent_log_segments::conversation::rules::Source;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// On whose authority the checkpoint is stored, with the guard `G` of a reopening and the proof `P` of a full log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Authority<G, P> {
    Live,
    StaleTurn,
    TurnPolicy,
    Reopen(G),
    Capacity(P),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthorityPlan {
    /// An update that is stored already may be acknowledged again.
    pub replays: bool,
    /// A closed turn settles its commands in the same transaction.
    pub settles_commands: bool,
    /// The checkpoint is written after the publication.
    pub writes_after: bool,
}

// Rule — Only the live recorder and a capacity settlement acknowledge a replay. A reopening and a capacity settlement write their checkpoint after the publication.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures checkpoint_authority_rule(authority, plan)))]
pub fn authority_plan<G, P>(authority: &Authority<G, P>) -> AuthorityPlan {
    AuthorityPlan {
        replays: matches!(authority, Authority::Live | Authority::Capacity(_)),
        settles_commands: matches!(authority, Authority::Live | Authority::StaleTurn),
        writes_after: matches!(authority, Authority::Reopen(_) | Authority::Capacity(_)),
    }
}

// Rule — Each authority publishes as its own source, and only the live recorder lends the row that it read.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures checkpoint_source_rule(authority, row, source)))]
pub fn authority_source<G, P, R>(authority: &Authority<G, P>, row: R) -> Source<R> {
    match authority {
        Authority::Live => Source::Live(row),
        Authority::StaleTurn => Source::StaleTurn,
        Authority::TurnPolicy => Source::TurnPolicy,
        Authority::Reopen(_) | Authority::Capacity(_) => Source::Checkpoint,
    }
}

/// The Agent in the transaction beside the one that the caller has read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CurrentAgent {
    pub same: bool,
    pub restarting: bool,
    /// The stored checkpoint belongs to a later Runtime.
    pub superseded: bool,
}

// Rule — A reopening needs exactly the Agent that it read. Any other writer needs one that neither restarts nor has a later Runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures checkpoint_open_rule(reopening, agent, open)))]
pub fn checkpoint_open(reopening: bool, agent: CurrentAgent) -> bool {
    if reopening {
        agent.same
    } else {
        !agent.restarting && !agent.superseded
    }
}

// Rule — Without a mutation, the previous checkpoint may move to the present end of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(reanchors => ensures checkpoint_reanchor_rule(mutation, same, reanchors)))]
pub fn reanchors(mutation: bool, same: bool) -> bool {
    !mutation && same
}

// Rule — A new checkpoint follows exactly the Agent and the checkpoint that the caller read, on a live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures checkpoint_unchanged_rule(agent, checkpoint, live, unchanged)))]
pub fn checkpoint_unchanged(agent: bool, checkpoint: bool, live: bool) -> bool {
    agent && checkpoint && live
}

/// What the new checkpoint says about the work that it is stored with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CheckpointedWork {
    /// The mutation is for the same Agent. Without a mutation there is none.
    pub mutation: Option<bool>,
    pub matches: bool,
    pub appends: bool,
    pub closes_turn: bool,
}

// Rule — A checkpoint describes its own Agent. Without a mutation it neither appends an entry nor closes a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(describes => ensures checkpoint_work_rule(work, describes)))]
pub fn describes_work(work: CheckpointedWork) -> bool {
    work.matches
        && match work.mutation {
            Some(own) => own,
            None => !work.appends && !work.closes_turn,
        }
}

/// How the checkpoint reaches the Agent row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckpointWrite {
    /// Against the row that was read.
    OnReadRow,
    /// Against the envelope after the publication.
    AfterPublication,
    /// The publication has installed it.
    Installed,
}

// Rule — A checkpoint is written exactly once, by the publication itself or after it.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures checkpoint_write_rule(mutation, writes_after, write)))]
pub fn checkpoint_write(mutation: bool, writes_after: bool) -> CheckpointWrite {
    if !mutation {
        CheckpointWrite::OnReadRow
    } else if writes_after {
        CheckpointWrite::AfterPublication
    } else {
        CheckpointWrite::Installed
    }
}

// Rule — A settled turn is published once. Every other authority also accepts an update that is stored already.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures checkpoint_once_rule(authority, published, accepted)))]
pub fn settles_once<G, P>(authority: &Authority<G, P>, published: bool) -> bool {
    published || !matches!(authority, Authority::StaleTurn | Authority::TurnPolicy)
}
