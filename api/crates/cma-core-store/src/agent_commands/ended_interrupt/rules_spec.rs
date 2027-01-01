verus! {
    /// The comparison can be asked for every ordered pair and has at most one answer for it.
    #[verifier::prophetic]
    pub open spec fn one_answer<'a, Value: 'a, Same: Fn(&'a Value, &'a Value) -> bool>(same: Same) -> bool {
        &&& forall |left: &'a Value, right: &'a Value| #[trigger] same.requires((left, right))
        &&& forall |left: &'a Value, right: &'a Value, first: bool, second: bool|
            #[trigger] same.ensures((left, right), first) && #[trigger] same.ensures((left, right), second)
                ==> first == second
    }

    #[verifier::prophetic]
    pub open spec fn ended_interrupt_proposal<
        'a, Agent, Logs, SameAgent: Fn(&'a Agent, &'a Agent) -> bool, SameLogs: Fn(&'a Logs, &'a Logs) -> bool,
    >(
        owned: bool, latest_turn: Option<u64>, operation_turn: u64, proposed: Proposal<'a, Agent, Logs>,
        expected: Proposal<'a, Agent, Logs>, same_agent: SameAgent, same_logs: SameLogs, result: bool,
    ) -> bool {
        let agents = (proposed.agent, expected.agent);
        let logs = (proposed.logs, expected.logs);
        if result {
            owned && latest_turn == Some(operation_turn)
                && same_agent.ensures(agents, true) && same_logs.ensures(logs, true)
        } else {
            !owned || latest_turn != Some(operation_turn)
                || same_agent.ensures(agents, false) || same_logs.ensures(logs, false)
        }
    }

    pub open spec fn ended_interrupt_sole_row<Row>(
        first: Option<Row>, second: Option<Row>, result: Result<Row, RowRefusal>,
    ) -> bool {
        match result {
            Ok(row) => first == Some(row) && second.is_none(),
            Err(RowRefusal::Conflict) => first.is_none(),
            Err(RowRefusal::Corrupt) => first.is_some() && second.is_some(),
        }
    }

    pub open spec fn ended_interrupt_command(
        command: StopCommand<'_>, agent_owner: &str, turn: u64, operation: u64, result: bool,
    ) -> bool {
        let owners_stop = command.interrupt && (command.person matches Some(subject) && subject@ == agent_owner@);
        let within_turn = turn <= command.event_cursor < operation;
        let changed_turn = command.recheck matches Some(reason) && reason is StopResponseTurnChanged;
        result <==> (owners_stop && within_turn && (command.blocked ==> changed_turn))
    }

    #[verifier::prophetic]
    pub open spec fn ended_interrupt_audit<'a, Value, Same: Fn(&'a Value, &'a Value) -> bool>(
        audit: &'a DispatchAuthority<Value>, command: &'a DispatchAuthority<Value>, same: Same, result: bool,
    ) -> bool {
        let agrees = |left: &'a Value, right: &'a Value, answer: bool| same.ensures((left, right), answer);
        let present = audit.dispatch.is_some() && command.dispatch.is_some()
            && audit.sandbox.is_some() && command.sandbox.is_some();
        if result {
            &&& present && audit.revision <= command.revision
            &&& agrees(&audit.dispatch->Some_0, &command.dispatch->Some_0, true)
            &&& agrees(&audit.agent, &command.agent, true)
            &&& agrees(&audit.owner, &command.owner, true)
            &&& agrees(&audit.actor, &command.actor, true)
            &&& agrees(&audit.source, &command.source, true)
            &&& agrees(&audit.credential, &command.credential, true)
            &&& agrees(&audit.kind, &command.kind, true)
            &&& agrees(&audit.sandbox->Some_0, &command.sandbox->Some_0, true)
        } else {
            ||| !present || audit.revision > command.revision
            ||| agrees(&audit.dispatch->Some_0, &command.dispatch->Some_0, false)
            ||| agrees(&audit.agent, &command.agent, false)
            ||| agrees(&audit.owner, &command.owner, false)
            ||| agrees(&audit.actor, &command.actor, false)
            ||| agrees(&audit.source, &command.source, false)
            ||| agrees(&audit.credential, &command.credential, false)
            ||| agrees(&audit.kind, &command.kind, false)
            ||| agrees(&audit.sandbox->Some_0, &command.sandbox->Some_0, false)
        }
    }

    pub open spec fn ended_interrupt_target_kind<Guarded, Retained>(
        guarded: Option<Guarded>, retained: Option<Retained>, result: StopTarget<Guarded>,
    ) -> bool {
        match result {
            StopTarget::Guarded(target) => guarded == Some(target),
            StopTarget::Unproven => guarded.is_none() && retained.is_some(),
            StopTarget::Untargeted => guarded.is_none() && retained.is_none(),
        }
    }

    pub open spec fn ended_interrupt_target(
        bound_agent: &str, agent: &str, end: TurnEnd, response: ResponseState,
        dispatch: Option<DispatchPosition>, operation: DispatchPosition, result: bool,
    ) -> bool {
        let settled_alike = (end is Completed && !(response is Failed) && !(response is Cancelled))
            || (end is Failed && !(response is Completed) && !(response is Cancelled));
        let earlier_here = dispatch matches Some(ran)
            && ran.generation == operation.generation && ran.sequence < operation.sequence;
        result <==> (bound_agent@ == agent@ && settled_alike && earlier_here)
    }

    #[verifier::prophetic]
    pub open spec fn ended_interrupt_lease<'a, Lease, Same: Fn(&'a Lease, &'a Lease) -> bool>(
        lane: Option<&'a Lease>, command: Option<&'a Lease>, same: Same, result: bool,
    ) -> bool {
        if lane.is_some() && command.is_some() {
            same.ensures((lane->Some_0, command->Some_0), result)
        } else {
            result == (lane.is_none() && command.is_none())
        }
    }

    pub open spec fn ended_interrupt_retirement<At, Lease>(
        revision: u64, ended_at: At, result: Option<Retirement<At, Lease>>,
    ) -> bool {
        match result {
            Some(write) => {
                &&& write.expected_revision == revision
                &&& write.revision as int == revision as int + 1
                &&& write.failed_at == ended_at
                &&& write.command_lease.is_none()
                &&& write.lane_lease.is_none()
            },
            None => revision == u64::MAX,
        }
    }
}
