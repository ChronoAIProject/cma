verus! {

pub open spec fn participant_control_route_rule<E, R>(
    control: &ParticipantControl<E, R>,
    requested: ParticipantKind,
    result: Option<&ParticipantControl<E, R>>,
) -> bool {
    let matching = (control is Execution) == (requested is Execution);
    &&& (result is Some) == matching
    &&& result is Some ==> result == Some(control)
}

} // verus!
