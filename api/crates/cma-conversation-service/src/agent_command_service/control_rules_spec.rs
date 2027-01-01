verus! {
    pub open spec fn runtime_support_rule(conversation: bool, interrupt: bool, steer: bool, support: Support) -> bool {
        &&& support.cancel <==> interrupt && conversation
        &&& support.steer <==> steer && conversation
        &&& support.resolve_approval <==> conversation
    }

    pub open spec fn supported_control_rule(support: Support, work: Work, supported: bool) -> bool {
        supported <==> match work {
            Work::Message => false,
            Work::Interrupt => support.cancel,
            Work::Steer => support.steer,
            Work::Answer(_) => support.resolve_approval,
        }
    }

    pub open spec fn control_inspection_rule(control: Control, revision: u64, active_turn: Option<u64>, inspection: Inspection) -> bool {
        let direct = {
            &&& control.work is Interrupt
            &&& control.supported
            &&& !control.recovering
            &&& control.expected_revision <= revision
            &&& active_turn == Some(control.target_turn)
        };
        match inspection {
            Inspection::Stale => revision != control.observed_revision,
            Inspection::Skip => revision == control.observed_revision && direct,
            Inspection::Ask => revision == control.observed_revision && !direct,
        }
    }

    pub open spec fn observes_stop_again_rule(end: StoreEnd, work: Work, left: Option<u128>, again: bool) -> bool {
        again <==> end is Conflict && work is Interrupt && left is Some && left != Some(0u128)
    }

    pub open spec fn newer_observation_rule(revision: u64, expected: u64, observed: u64, left: u128, newer: bool) -> bool {
        newer <==> expected < revision && observed <= revision && left > 0
    }

    pub open spec fn another_response_rule(queued: &str, running: &str, other: bool) -> bool {
        !other <==> queued@ == running@
    }

    pub open spec fn active_target_rule(state: WorkState, turn: Option<u64>, active_turn: Option<u64>, active: bool) -> bool {
        active <==> !(state is Ended) && turn is Some && turn == active_turn
    }

    pub open spec fn offers_send_now_rule(view: SendNow, offered: bool) -> bool {
        offered <==> {
            &&& view.target_active && view.may_cancel
            &&& view.may_operate && view.may_interact
            &&& !(view.credential is Delegated || view.credential is Binding || view.credential is RequestBoundRead)
            &&& view.store_supports
            &&& !view.needs_money
        }
    }
}
