// The exact choices of a control that writes a log without segments.

verus! {

pub open spec fn legacy_step_rule(entries: usize, step: LegacyStep) -> bool {
    if entries > 0 {
        step is Append
    } else {
        step is Carry
    }
}

pub open spec fn proved_history_rule(valid: Option<bool>, proved: bool) -> bool {
    proved <==> valid == Some(true)
}

}
