use cma_trigger::admitted_agent_readback_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_admitted_agent_receipt() {
    assert("owner"@ != "other"@) by(compute);
    let fingerprint = [b'a'; 64];
    assert forall|i: int| 0 <= i < 64 implies (#[trigger] fingerprint@[i]) == b'a' by {};
    let accepted = admitted_agent_receipt(
        AdmissionKeyIdentity {id: "receipt", owner: "owner", key: "key"},
        StoredAdmissionKeyIdentity {
            id: Some("receipt"), owner: Some("owner"), key: Some("key"), fingerprint: &fingerprint,
        },
    );
    assert(accepted);
    let foreign = admitted_agent_receipt(
        AdmissionKeyIdentity {id: "receipt", owner: "owner", key: "key"},
        StoredAdmissionKeyIdentity {
            id: Some("receipt"), owner: Some("other"), key: Some("key"), fingerprint: &fingerprint,
        },
    );
    assert(!foreign); // checks admitted_agent_receipt_result with check_admitted_agent_receipt in admitted_agent_readback_requires_exact_receipt_and_hierarchy
}

pub fn check_admitted_agent_lineage() {
    let parent = AdmissionAgentParent {owner: "owner", sandbox: Some("sandbox"), workspace: Some("workspace")};
    let agent = AdmissionAgentIdentity {
        id: "agent", owner: "owner", sandbox: "sandbox", workspace: "workspace",
        key: "key", origin: AdmissionAgentOrigin::Manual,
    };
    let refused = admitted_agent_lineage(
        parent, agent, Some(AdmissionAgentReceipt {agent: Some("agent"), sandbox: None}),
        AdmissionAgentOrigin::Manual, "key",
    );
    assert(!refused); // checks admitted_agent_lineage_result with check_admitted_agent_lineage in admitted_agent_readback_requires_exact_receipt_and_hierarchy
    let direct = admitted_agent_lineage(parent, agent, None, AdmissionAgentOrigin::Manual, "key");
    assert(direct);
    let wrong_origin = admitted_agent_lineage(parent, agent, None, AdmissionAgentOrigin::WorkspaceProfile(1), "key");
    assert(!wrong_origin);
    let bound = admitted_agent_lineage(
        parent, agent, Some(AdmissionAgentReceipt {agent: Some("agent"), sandbox: Some("sandbox")}),
        AdmissionAgentOrigin::WorkspaceProfile(1), "another-key",
    );
    assert(bound);
}

pub fn check_require_admitted_agent(observed: u64) {
    let missing = require_admitted_agent::<u64, u8>(true, None, 7);
    assert(missing == Err(7u8)); // checks require_admitted_agent_result with check_require_admitted_agent in admitted_agent_readback_requires_exact_receipt_and_hierarchy
    let absent = require_admitted_agent::<u64, u8>(false, None, 7);
    assert(absent == Ok(None));
    let readback = require_admitted_agent(true, Some(observed), 7u8);
    assert(readback == Ok(Some(observed)));
}
}
