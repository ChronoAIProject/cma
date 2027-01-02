verus! {

#[verifier::prophetic]
pub open spec fn saved_stop_matches<'a, E, F: FnOnce(&'a E, &'a E) -> bool>(
    accepted: &AcceptedStopPredecessor<'a, E>,
    saved: &SavedStopPredecessor<'a, E>,
    same: F,
) -> bool {
    &&& saved.revision as int == accepted.revision as int
    &&& saved.conversation@ == accepted.conversation@
    &&& saved.generation == accepted.generation
    &&& saved.closed_incarnation as int + 1 == accepted.incarnation as int
    &&& saved.restart_incarnation == accepted.incarnation
    &&& saved.close_operation is None && saved.close_digest is None
    &&& (saved.evidence matches Some(evidence) && super::control_helper_rules::comparison_equal((evidence, accepted.evidence), same))
    &&& accepted.evidence_agent@ == accepted.agent@
    &&& accepted.evidence_operation@ == accepted.operation@
    &&& (saved.command_operation matches Some(command) ==> command@ == accepted.operation@)
}

#[verifier::prophetic]
pub open spec fn restart_predecessor_rule<'a, E, F: FnOnce(&'a E, &'a E) -> bool>(
    accepted: &AcceptedStopPredecessor<'a, E>,
    saved: Option<&SavedStopPredecessor<'a, E>>,
    times: Option<PredecessorTimes>,
    same: F,
    step: RestartPredecessorStep<'a>,
) -> bool {
    let matched = saved matches Some(record) && saved_stop_matches(accepted, record, same)
        && record.stopped_at is Some;
    let ordered = times matches Some(t)
        && ((t.stopped, t.completed, t.accepted) matches (Some(stopped), Some(completed), Some(accepted))
            && completed <= stopped && stopped <= accepted);
    &&& (step is ReadTimes <==> matched && times is None)
    &&& (step matches RestartPredecessorStep::ReadTimes(at)
        ==> (saved matches Some(record) && record.stopped_at == Some(at)))
    &&& (step is Confirmed <==> matched && ordered)
    &&& (step is Refuse <==> !matched || times is Some && !ordered)
}

}
