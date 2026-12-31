verus! {

pub open spec fn cooperative_handoff_step_result(
    observed: CooperativeAuthority,
    step: CooperativeHandoffStep,
) -> bool {
    &&& (observed == CooperativeAuthority::Cancelled(true) ==> step is DetachCancelled)
    &&& (observed == CooperativeAuthority::Cancelled(false) ==> step is ObserveCurrent)
    &&& (step is ReadAgent <==> observed == CooperativeAuthority::Current(true))
    &&& (step is Skip <==> observed == CooperativeAuthority::Current(false))
}

pub open spec fn cooperative_handoff_snapshot_result<Agent, ReadError, Timeout>(
    observed: Result<Result<Option<Agent>, ReadError>, Timeout>,
    result: Option<Option<Agent>>,
) -> bool {
    &&& (result is Some <==> observed is Ok && observed->Ok_0 is Ok)
    &&& (result is Some ==> result->Some_0 == observed->Ok_0->Ok_0)
}

}
