verus! {

pub open spec fn runtime_update_rule(facts: RuntimeUpdateFacts, result: UpdateDecision) -> bool {
    let newer = facts.current_version.is_some()
        && facts.current_version.unwrap()@ != facts.latest_version@;
    let report = !facts.followup && !facts.pending;
    let in_flight = !facts.followup && facts.pending && !facts.failed;
    &&& (result.can_update <==> facts.service_allows_update && !facts.followup)
    &&& (result.update_available <==> newer && facts.confirmed && facts.qualified && facts.same_home)
    &&& ((result.state is Failed) <==> !facts.followup && facts.pending && facts.failed)
    &&& ((result.state is Updating) <==> in_flight && facts.started && !facts.reviving)
    &&& ((result.state is Queued) <==> facts.followup || (in_flight && (!facts.started || facts.reviving)))
    &&& ((result.state is Available) <==> report && result.update_available)
    &&& ((result.state is UpToDate) <==> report && !result.update_available)
}

}
