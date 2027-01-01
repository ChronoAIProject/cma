verus! {

pub open spec fn replay_window_identity_rule(
    held: &ReplayWindowIdentity<'_>,
    reported: &ReplayWindowIdentity<'_>,
    current: bool,
) -> bool {
    current <==> held.agent@ == reported.agent@ && held.created_at@ == reported.created_at@
}

pub open spec fn replay_entry_action_rule(
    candidate: Option<&str>,
    started: Option<u64>,
    action: ReplayEntryAction,
) -> bool {
    match action {
        ReplayEntryAction::Keep => candidate is None,
        ReplayEntryAction::Corrupt => candidate is Some && started is None,
        ReplayEntryAction::ReadCommand(turn) => candidate is Some && started == Some(turn),
    }
}

pub open spec fn replay_owner_matches(expected: &ResourceOwner, observed: &ResourceOwner) -> bool {
    match (expected, observed) {
        (ResourceOwner::Person { subject: expected }, ResourceOwner::Person { subject: observed })
        | (ResourceOwner::Organization { subject: expected }, ResourceOwner::Organization { subject: observed }) =>
            expected.0@ == observed.0@,
        _ => false,
    }
}

pub open spec fn replay_command_identity_rule(
    expected: &ExpectedReplayCommand<'_>,
    observed: &ObservedReplayCommand<'_>,
    exact: bool,
) -> bool {
    exact <==> (
        observed.operation is SendMessage
        && replay_owner_matches(expected.owner, observed.owner)
        && expected.agent@ == observed.agent@
        && expected.agent@ == observed.claim_agent@
        && expected.command@ == observed.command@
        && expected.command@ == observed.claim_command@
        && expected.sequence == observed.dispatch_turn
        && expected.turn == expected.sequence
        && expected.appended_at@ == observed.fenced_at@
    )
}

pub open spec fn replay_time_rule(admitted_ns: i128, created_ns: i128, current: bool) -> bool {
    !current <==> admitted_ns < created_ns
}


pub open spec fn replay_page_actions_rule(
    inputs: Seq<ReplayEntryInput<'_>>,
    actions: Seq<ReplayEntryAction>,
) -> bool {
    &&& actions.len() <= inputs.len()
    &&& actions.len() < inputs.len() ==> actions.len() > 0 && actions.last() is Corrupt
    &&& forall |i: int| 0 <= i < actions.len() ==>
        replay_entry_action_rule(inputs[i].candidate, inputs[i].started, #[trigger] actions[i])
    &&& forall |i: int| 0 <= i < actions.len() - 1 ==> !(#[trigger] actions[i] is Corrupt)
}

}
