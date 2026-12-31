verus! {

pub open spec fn supported_control_rule(
    kind: ControlKind, interrupt: bool, steer: bool, approval: bool, supported: bool,
) -> bool {
    supported <==> (kind is Interrupt && interrupt) || (kind is Steer && steer) || (kind is Approval && approval)
}

pub open spec fn control_target_rule(ended: bool, turn: Option<u64>, active: Option<u64>, is_active: bool) -> bool {
    is_active <==> turn is Some && active == turn && !ended
}

pub open spec fn send_now_rule(target_active: bool, state: SendNowState, shown: bool) -> bool {
    let refused = !state.permitted || !state.own_session || !state.unfunded;
    let impossible = !target_active || !state.interruptible || !state.cancel || !state.stored;
    !shown <==> refused || impossible
}

pub open spec fn review_page_rule(rows: usize, after: u64, valid: bool) -> bool {
    valid <==> 0 < rows <= 4 && after < 0x8000_0000_0000_0000
}

pub open spec fn review_row_rule(same_scope: bool, ended: bool, dispatched: bool, waits: bool) -> bool {
    !waits <==> ended || !dispatched || !same_scope
}

}
