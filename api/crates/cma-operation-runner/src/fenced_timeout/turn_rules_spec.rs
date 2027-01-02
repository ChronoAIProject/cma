verus! {

pub open spec fn turn_claim_window_result(
    now: Option<u64>, lease_end: Option<u64>, deadline: Option<u64>, window: ClaimWindow,
) -> bool {
    let live = deadline is None || now is None || now.unwrap() < deadline.unwrap();
    let fits = lease_end is None || deadline is None || lease_end.unwrap() < deadline.unwrap();
    match window {
        ClaimWindow::Expired => !live,
        ClaimWindow::QueueDeadline => live && !fits,
        ClaimWindow::LeaseDeadline => live && fits,
    }
}

pub open spec fn turn_binding_result(
    binding: ControlBinding<'_>, control: ControlRecord<'_>, source: SourceRecord<'_>, valid: bool,
) -> bool {
    let control_key = control.command@ == binding.command@ && control.response is None;
    let source_key = source.message && source.command@ == binding.response_command@
        && source.command@ != binding.command@ && source.command@.len() > 0
        && source.agent@ == control.agent@
        && (source.response matches Some(id) && id@ == binding.response@);
    let turn = Some(binding.turn);
    let turns = source.dispatched_turn == turn && control.target == turn
        && (control.dispatched_turn is None || control.dispatched_turn == turn);
    valid <==> control_key && source_key && turns
}

}
