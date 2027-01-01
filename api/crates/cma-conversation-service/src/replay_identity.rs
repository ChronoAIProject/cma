use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::resource_access::ResourceOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("replay_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayWindowIdentity<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayEntryAction {
    Keep,
    Corrupt,
    ReadCommand(u64),
}

// Rule — A replay window must name the authorized Agent and its exact incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures replay_window_identity_rule(&held, &reported, current),
))]
pub fn replay_window_identity(
    held: ReplayWindowIdentity<'_>,
    reported: ReplayWindowIdentity<'_>,
) -> bool {
    held.agent == reported.agent && held.created_at == reported.created_at
}

// Rule — Keep an entry with no command candidate. Only its original TurnStarted can ask for the candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures replay_entry_action_rule(candidate, started, action),
))]
pub fn replay_entry_action(
    candidate: Option<&str>,
    started: Option<u64>,
) -> ReplayEntryAction {
    match candidate {
        None => ReplayEntryAction::Keep,
        Some(_) => match started {
            None => ReplayEntryAction::Corrupt,
            Some(turn) => ReplayEntryAction::ReadCommand(turn),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedReplayCommand<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub owner: &'a ResourceOwner,
    pub turn: u64,
    pub sequence: u64,
    pub appended_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedReplayCommand<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub owner: &'a ResourceOwner,
    pub operation: AgentOperationKind,
    pub dispatch_turn: u64,
    pub claim_command: &'a str,
    pub claim_agent: &'a str,
    pub fenced_at: &'a str,
}

// Rule — Parse the timestamps only for an exact retained Message, authorization, dispatch, claim and event sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(exact =>
    ensures replay_command_identity_rule(expected, observed, exact),
))]
pub fn replay_command_identity(
    expected: &ExpectedReplayCommand<'_>,
    observed: &ObservedReplayCommand<'_>,
) -> bool {
    let owner = match (expected.owner, observed.owner) {
        (ResourceOwner::Person { subject: expected }, ResourceOwner::Person { subject: observed })
        | (ResourceOwner::Organization { subject: expected }, ResourceOwner::Organization { subject: observed }) => expected.as_str() == observed.as_str(),
        _ => false,
    };
    expected.command == observed.command
        && expected.agent == observed.agent
        && owner
        && matches!(observed.operation, AgentOperationKind::SendMessage)
        && expected.turn == observed.dispatch_turn
        && expected.sequence == expected.turn
        && expected.command == observed.claim_command
        && expected.agent == observed.claim_agent
        && expected.appended_at == observed.fenced_at
}

// Rule — The admitted command cannot predate its Agent incarnation. Read the response only after that check.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures replay_time_rule(admitted_ns, created_ns, current),
))]
pub fn replay_time(admitted_ns: i128, created_ns: i128) -> bool {
    admitted_ns >= created_ns
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayEntryInput<'a> {
    pub candidate: Option<&'a str>,
    pub started: Option<u64>,
}

// Rule — Visit every original entry in order through the first structurally invalid candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(actions =>
    ensures replay_page_actions_rule(inputs@, actions@),
))]
pub fn replay_page_actions<'a>(inputs: &[ReplayEntryInput<'a>]) -> Vec<ReplayEntryAction> {
    let mut index = 0;
    let mut actions = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= inputs@.len(),
            index == actions@.len(),
            forall |i: int| 0 <= i < index ==> (
                replay_entry_action_rule(inputs@[i].candidate, inputs@[i].started, #[trigger] actions@[i])
                && !(actions@[i] is Corrupt)
            ),
        decreases inputs@.len() - index,
    ))]
    while index < inputs.len() {
        let candidate = &inputs[index];
        let action = replay_entry_action(candidate.candidate, candidate.started);
        actions.push(action);
        if matches!(action, ReplayEntryAction::Corrupt) {
            return actions;
        }
        index += 1;
    }
    actions
}
