//! Decide when a checkpoint may be stored and what must be stored with it.
use crate::agent_log_segments::conversation::rules::Source;
use crate::agent_log_segments::writer_commit::rules::stored_exactly;
use crate::compared::rules::{same_values, Compared};
use cma_sandbox_domain::status::AgentStatus;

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
pub struct CurrentAgent<'a, A, E> {
    pub agent: Compared<'a, A, A, E>,
    /// The status in the transaction.
    pub status: AgentStatus,
    /// The Runtime of the stored checkpoint.
    pub stored_generation: Option<u64>,
    /// The Runtime that the caller has read.
    pub generation: Option<u64>,
}

// Rule — A reopening needs exactly the Agent that it read. Any other writer needs one that neither restarts nor has a later Runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    requires one_answer(found.agent),
    ensures checkpoint_open_rule(reopening, found, open),
))]
pub fn checkpoint_open<'a, A, E: Fn(&'a A, &'a A) -> bool>(
    reopening: bool,
    found: CurrentAgent<'a, A, E>,
) -> bool {
    if reopening {
        return same_values(found.agent);
    }
    let superseded = match (found.stored_generation, found.generation) {
        (Some(stored), Some(current)) => stored > current,
        (Some(_), None) => true,
        (None, _) => false,
    };
    !matches!(found.status, AgentStatus::Restarting) && !superseded
}

// Rule — Without a mutation, the previous checkpoint may move to the present end of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(reanchors =>
    requires forall |left: &'a C, right: &'a C| #[trigger] equal.requires((left, right)),
        moved matches Some(moved) ==> crate::rules::single_answer(equal, (moved, next)),
    ensures checkpoint_reanchor_rule(mutation, moved, next, equal, reanchors),
))]
pub fn reanchors<'a, C, E: Fn(&'a C, &'a C) -> bool>(
    mutation: bool,
    moved: Option<&'a C>,
    next: &'a C,
    equal: E,
) -> bool {
    !mutation && stored_exactly(moved, next, equal)
}

// Rule — A new checkpoint follows exactly the Agent and the checkpoint that the caller read, on a live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires one_answer(agent), one_answer(checkpoint),
    ensures checkpoint_unchanged_rule(agent, checkpoint, status, unchanged),
))]
pub fn checkpoint_unchanged<'a, A, E, C, F>(
    agent: Compared<'a, A, A, E>,
    checkpoint: Compared<'a, C, C, F>,
    status: AgentStatus,
) -> bool
where
    E: Fn(&'a A, &'a A) -> bool,
    F: Fn(&'a C, &'a C) -> bool,
{
    same_values(agent) && same_values(checkpoint) && status.is_live()
}

// Rule — A checkpoint is stored for the Agent that was read, never for another one.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures checkpoint_own_rule(updated, current, own)))]
pub fn updates_own_agent(updated: &str, current: &str) -> bool {
    updated == current
}

/// What the new checkpoint says about the work that it is stored with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointedWork<'a, C, A, E> {
    pub mutation: bool,
    /// The checkpoint beside the Agent that it must describe.
    pub checkpoint: Compared<'a, C, A, E>,
    /// The number of entries that the checkpoint appends.
    pub appended: usize,
    pub closes_turn: bool,
}

// Rule — A checkpoint describes its own Agent. Without a mutation it neither appends an entry nor closes a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(describes =>
    requires one_answer(work.checkpoint),
    ensures checkpoint_work_rule(work, describes),
))]
pub fn describes_work<'a, C, A, E: Fn(&'a C, &'a A) -> bool>(
    work: CheckpointedWork<'a, C, A, E>,
) -> bool {
    let CheckpointedWork {
        mutation,
        checkpoint,
        appended,
        closes_turn,
    } = work;
    same_values(checkpoint) && (mutation || (appended == 0 && !closes_turn))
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
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures log_checkpoint_write_rule(mutation, writes_after, write)))]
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

// Rule — A closed turn settles its commands only for the live recorder and for a stale turn.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures checkpoint_settlement_rule(authority, closed, settles)))]
pub fn settles_turn<G, P>(authority: &Authority<G, P>, closed: bool) -> bool {
    authority_plan(authority).settles_commands && closed
}
