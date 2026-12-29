verus! {

pub open spec fn binding_lifecycle_rule(facts: Lifecycle, accepted: bool) -> bool {
    let versioned = facts.revision > 0 && facts.generation > 0
        && (facts.level == 1 || facts.level == 2);
    let chronological = exists |created: u64, updated: u64|
        facts.timestamps == Some((created, updated)) && created <= updated;
    let earlier = forall |generation: u64| facts.previous == Some(generation)
        ==> generation < facts.generation;
    let borrowed = forall |ids: (&str, &str)| facts.borrowed_agent == Some(ids)
        ==> ids.0@.len() > 0 && ids.1@.len() > 0
            && facts.level == 1 && facts.previous is None
            && (facts.state is Ready || facts.state is Retired)
            && (facts.work is Idle || facts.work is RetireCurrentConversations);
    let settled = facts.state is Ready ==> facts.work is Idle && facts.previous is None;
    let provisionable = facts.state is Provisioning ==> !(facts.work is Idle) && facts.has_environment;
    accepted == (versioned && chronological && earlier && borrowed && settled && provisionable)
}

}
