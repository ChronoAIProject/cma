use cma_conversation_service::resource_participant_route::{
    participant_control_route, ParticipantControl, ParticipantKind,
};

verus! {

pub fn wrong_member_kind_cannot_reuse_the_control(
    control: &ParticipantControl<u32, u32>,
    requested: ParticipantKind,
) {
    let release = ParticipantControl::Release(39u32);
    let refused = participant_control_route::<u32, u32>(&release, ParticipantKind::Execution);
    assert(refused is None); // checks participant_control_route_rule with wrong_member_kind_cannot_reuse_the_control in participant_control_requires_the_original_member_kind
    let retained = participant_control_route::<u32, u32>(&release, ParticipantKind::Release);
    assert(retained == Some(&release));
    let execution = ParticipantControl::Execution(17u32);
    let refused_release = participant_control_route::<u32, u32>(&execution, ParticipantKind::Release);
    assert(refused_release is None);
    let retained_execution = participant_control_route::<u32, u32>(&execution, ParticipantKind::Execution);
    assert(retained_execution == Some(&execution));
    let selected = participant_control_route(control, requested);
    assert(selected is Some ==> selected == Some(control));
}

} // verus!
