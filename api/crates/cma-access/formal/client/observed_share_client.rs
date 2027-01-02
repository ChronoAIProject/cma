use cma_access::observed_share::{observed_share_applies, observed_share_positions, observed_share_positions_prefix, observed_share_scope_rule};
use cma_types::resource_access::{ResourceOwner, ResourceScope, ResourceSelector, ResourceShare, SharingIsolation};
use cma_types::{AgentId, SandboxId, SubjectId};
use vstd::prelude::*;

verus! {

fn matching_agent_does_not_make_a_foreign_sandbox_share_visible() {
    proof { reveal_strlit("sandbox"); reveal_strlit("other"); }
    let scope = ResourceScope {
        sandbox_id: SandboxId("sandbox".to_owned()),
        agent_id: Some(AgentId("agent".to_owned())),
        owner: ResourceOwner::Person { subject: SubjectId("owner".to_owned()) },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let selector = ResourceSelector::Agent { agent_id: AgentId("agent".to_owned()) };
    let local = observed_share_applies(&SandboxId("sandbox".to_owned()), &selector, &scope);
    let foreign = observed_share_applies(&SandboxId("other".to_owned()), &selector, &scope);
    assert(local && !foreign); // checks observed_share_scope_rule with observed_share_client::matching_agent_does_not_make_a_foreign_sandbox_share_visible in store_snapshot::observed_share_needs_row_sandbox_and_selector
}

fn check_observed_share_positions(
    scope: &ResourceScope, one: (SandboxId, ResourceShare), other: (SandboxId, ResourceShare),
    miss1: (SandboxId, ResourceShare), miss2: (SandboxId, ResourceShare),
    miss3: (SandboxId, ResourceShare), third: (SandboxId, ResourceShare),
    fourth: (SandboxId, ResourceShare),
)
    requires
        observed_share_scope_rule(&one.0, &one.1.selector, scope, true),
        observed_share_scope_rule(&other.0, &other.1.selector, scope, true),
        observed_share_scope_rule(&third.0, &third.1.selector, scope, true),
        observed_share_scope_rule(&fourth.0, &fourth.1.selector, scope, true),
        observed_share_scope_rule(&miss1.0, &miss1.1.selector, scope, false),
        observed_share_scope_rule(&miss2.0, &miss2.1.selector, scope, false),
        observed_share_scope_rule(&miss3.0, &miss3.1.selector, scope, false),
{
    let none = observed_share_positions(&[], scope);
    let single = observed_share_positions(&[one], scope);
    let late = observed_share_positions(&[miss1, other], scope);
    let mixed = observed_share_positions(&[third, miss2, fourth, miss3], scope);
    proof { reveal_with_fuel(observed_share_positions_prefix, 5); }
    assert(none@ =~= seq![] && single@ =~= seq![0usize] && late@ =~= seq![1usize] && mixed@ =~= seq![0usize, 2usize]); // checks observed_share_positions_rule with observed_share_client::check_observed_share_positions in store_snapshot::observed_share_needs_row_sandbox_and_selector
}

}
