use cma_access::observed_share::observed_share_applies;
use cma_types::resource_access::{ResourceOwner, ResourceScope, ResourceSelector, SharingIsolation};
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

}
