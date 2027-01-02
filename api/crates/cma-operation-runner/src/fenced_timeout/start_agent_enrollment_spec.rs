verus! {

pub open spec fn startup_tool_scope_result<Parents: Copy, Creation: Copy, Error>(
    parents: Option<Parents>, creation: Option<&Result<Creation, Error>>,
    lineage: Option<bool>, step: StartupToolScopeStep<Parents, Creation>,
) -> bool {
    let created = parents is Some && (creation matches Some(creation) && creation is Ok);
    let observed_parents = parents->Some_0;
    let observed_creation = creation->Some_0->Ok_0;
    &&& (step is ReadCreation <==> parents is Some && creation is None)
    &&& (step is ReadCreation ==> step == StartupToolScopeStep::ReadCreation(observed_parents))
    &&& (step is CheckLineage <==> created && lineage is None)
    &&& (step is CheckLineage ==> step == StartupToolScopeStep::CheckLineage(observed_parents, observed_creation))
    &&& (step is ReadCredential <==> created && (lineage matches Some(valid) && valid))
    &&& (step is ReadCredential ==> step == StartupToolScopeStep::ReadCredential(observed_parents, observed_creation))
    &&& (step is Refuse <==> parents is None
        || (creation matches Some(creation) && creation is Err)
        || (created && (lineage matches Some(valid) && !valid)))
}

pub open spec fn startup_tool_clock_result<Error>(time: Result<u64, Error>, seconds: Option<u64>) -> bool {
    &&& (seconds is None <==> time is Err)
    &&& (seconds matches Some(seconds) ==> time == Ok(seconds))
}

pub open spec fn startup_retained_tool_result<Agent: Copy>(
    identity: Option<bool>, agent: Option<Agent>, fence: Option<bool>, step: StartupRetainedToolStep<Agent>,
) -> bool {
    let identity_matches = identity matches Some(valid) && valid;
    &&& (step is ReadIdentity <==> identity is None)
    &&& (step is CheckFence <==> identity_matches && agent is Some && fence is None)
    &&& (step matches StartupRetainedToolStep::CheckFence(observed) ==> agent == Some(observed))
    &&& (step is Accept <==> identity_matches && agent is Some && (fence matches Some(fence) && fence))
    &&& (step is Refuse <==> (identity matches Some(valid) && !valid)
        || (identity_matches && (agent is None || (fence matches Some(fence) && !fence))))
}

}
