verus! {
    pub open spec fn pinned_observation_rule(revision: Option<u64>, binding: Option<u64>, pinned: bool) -> bool {
        !pinned <==> revision is None && binding is None
    }

    pub open spec fn retained_agent_rule(agent: Retained<'_>) -> bool {
        &&& agent.pinned is None
        &&& !agent.stop_requested
        &&& agent.conversation is Some
        &&& agent.runtime_generation is Some
        &&& agent.booted
        &&& agent.parent is Active
    }

    pub open spec fn running_control_rule(agent: Retained<'_>, work: Work) -> bool {
        agent.active_turn is Some && match work {
            Work::Message => false,
            Work::Interrupt => agent.may_interrupt && (agent.state is Working || agent.state is WaitingApproval),
            Work::Steer => agent.may_steer && agent.state is Working,
            Work::Answer(_) => agent.state is WaitingApproval,
        }
    }

    pub open spec fn retained_refresh_rule(agent: Retained<'_>, work: Work, order: Option<Order>, external_event: bool, refresh: Refresh) -> bool {
        let follows = work is Message && !external_event && !(agent.state is Other)
            && (order == Some(Order::Append) || order == Some(Order::AfterLatestTurn));
        match refresh {
            Refresh::Creation => false,
            Refresh::Retained => retained_agent_rule(agent) && follows,
            Refresh::RetainedControl => retained_agent_rule(agent) && running_control_rule(agent, work),
            Refresh::Disabled => !retained_agent_rule(agent) || (!follows && !running_control_rule(agent, work)),
        }
    }

    pub open spec fn follows_turn_rule(refresh: Refresh, active_turn: Option<u64>, follows: bool) -> bool {
        follows <==> active_turn is Some && refresh is Retained
    }

    pub open spec fn gained_binding_rule(refresh: Refresh, binding: Option<u64>, changed: bool) -> bool {
        changed <==> binding is Some && (refresh is Retained || refresh is RetainedControl)
    }

    pub open spec fn regressed_rule(previous: u64, next: u64, back: bool) -> bool {
        !back <==> next >= previous
    }
}
