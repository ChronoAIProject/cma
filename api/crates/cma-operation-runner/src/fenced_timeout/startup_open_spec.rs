verus! {

pub open spec fn startup_checkout_detail_result(rejected: &[u8], detail: Option<usize>) -> bool {
    let prefix = b"agent_worktree_checkout_retained: "@;
    let has_prefix = rejected@.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] rejected@[i] == prefix[i]);
    &&& (detail is Some <==> has_prefix)
    &&& (detail matches Some(offset) ==> offset == prefix.len())
}

pub open spec fn startup_open_action_result<Ready, Delay, Wake, Skill, Worktree, Write>(
    observed: Result<Ready, StartupOpenFailure<Delay, Wake, Skill, Worktree, Write>>,
    action: StartupOpenAction<Ready, Delay, Wake, Skill, Worktree, Write>,
) -> bool {
    &&& (action matches StartupOpenAction::Return(Ok(ready)) ==> observed == Ok(ready))
    &&& (action matches StartupOpenAction::Return(Err(error)) ==> observed == Err(StartupOpenFailure::Effect(error)))
    &&& (action is Return <==> (observed is Ok || observed matches Err(StartupOpenFailure::Effect(_))))
    &&& (action is RecordHold <==> observed is Err && observed->Err_0 is StartupHold)
    &&& (action matches StartupOpenAction::RecordWorktree(evidence, error) ==>
        observed == Err(StartupOpenFailure::Worktree(evidence)) && error is Fatal)
    &&& (action matches StartupOpenAction::RecordSkill(evidence, error) ==>
        observed == Err(StartupOpenFailure::Skill(evidence)) && error is Fatal)
    &&& (action matches StartupOpenAction::Stop(stop, error) ==> error is CustodyLost && (
        (stop == Ok(Outcome::StaleFence) && observed is Err && observed->Err_0 is StaleFence)
        || (stop == Ok(Outcome::Superseded) && observed is Err && observed->Err_0 is Superseded)
        || (stop matches Err(original) && observed == Err(StartupOpenFailure::Write(original)))))
}

pub open spec fn startup_open_payload_result<Payload, Skills>(
    pinned_payload: Option<Payload>, retained_skills: Option<Skills>,
    result: StartupOpenPayload<Payload, Skills>,
) -> bool {
    &&& (result is Replay <==> pinned_payload is Some)
    &&& (result matches StartupOpenPayload::Replay(payload) ==> pinned_payload == Some(payload))
    &&& (result matches StartupOpenPayload::Build(skills) ==> skills == retained_skills)
}

pub open spec fn startup_open_continuation_result<Reply>(
    route: StartupOpenRoute, direct_reply: Option<Reply>,
    result: StartupOpenContinuation<Reply>,
) -> bool {
    &&& (result is UseDirect <==> direct_reply is Some)
    &&& (result matches StartupOpenContinuation::UseDirect(reply) ==> direct_reply == Some(reply))
    &&& (result matches StartupOpenContinuation::Inspect { poll_notice } ==>
        poll_notice == (route is InspectWithNotice))
}

pub open spec fn startup_open_after_hydration_result<Reply, Error>(
    first_reply: Reply, hydrated: Result<(), Error>, result: StartupOpenHydration<Reply>,
) -> bool {
    &&& (result is Retry <==> hydrated is Ok)
    &&& (result matches StartupOpenHydration::Retry(reply) ==> reply == first_reply)
    &&& (result matches StartupOpenHydration::Return(reply) ==> reply == first_reply)
}

}
