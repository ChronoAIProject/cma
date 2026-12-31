verus! {

pub open spec fn agent_log_prior_proof_fence(
    id: &str, incarnation: &str, head: i64, agent: i64, plan: PriorProof,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.incarnation.0@ == "head.incarnation"@ && plan.incarnation.1@ == incarnation@
        && plan.either@ == "$or"@
        && (plan.branches@[0] matches PriorRevision::EarlierHead { comparison, head: prior }
            && comparison@ == "$lt"@ && prior.0@ == "head.revision"@ && prior.1 == head)
        && (plan.branches@[1] matches PriorRevision::SameHeadEarlierAgent { head: equal, comparison, agent: prior }
            && equal.0@ == "head.revision"@ && equal.1 == head && comparison@ == "$lt"@
            && prior.0@ == "agent_revision"@ && prior.1 == agent)
}

pub open spec fn agent_log_prepared_agent_fence(
    id: &str, incarnation: &str, agent: i64, head: i64, plan: PreparedAgent,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.incarnation.0@ == "agent_log_incarnation"@ && plan.incarnation.1@ == incarnation@
        && plan.agent_revision.0@ == "revision"@ && plan.agent_revision.1 == agent
        && plan.head_revision.0@ == "agent_log_head_revision"@ && plan.head_revision.1 == head
        && plan.update@ == "$set"@
}

pub open spec fn agent_log_gate_replacement(
    id: &str, revision: i64, admission: i64, plan: GateFence,
) -> bool {
    plan.collection@ == "agent_log_gates"@
        && plan.identity.0@ == "_id"@ && plan.identity.1@ == id@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.revision.0@ == "revision"@ && plan.revision.1 == revision
        && plan.admission.0@ == "admission_fence"@ && plan.admission.1 == admission
}

pub open spec fn agent_log_gate_increment(
    id: &str, revision: i64, admission: i64, plan: EnabledGate,
) -> bool {
    agent_log_gate_replacement(id, revision, admission, plan.fence)
        && plan.policy.0@ == "policy.enabled"@ && plan.policy.1
        && plan.update@ == "$inc"@ && plan.delta == 1
}

}
