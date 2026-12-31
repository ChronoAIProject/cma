verus! {

pub open spec fn admitted_agent_receipt_result(
    expected: AdmissionKeyIdentity, observed: StoredAdmissionKeyIdentity, result: bool,
) -> bool {
    let exact = observed.id is Some && observed.id->0@ == expected.id@
        && observed.owner is Some && observed.owner->0@ == expected.owner@
        && observed.key is Some && observed.key->0@ == expected.key@;
    let bytes = observed.fingerprint@;
    result == (exact && bytes.len() == 64
        && forall|i: int| 0 <= i < bytes.len() ==>
            (b'0' <= #[trigger] bytes[i] <= b'9' || b'a' <= bytes[i] <= b'f'))
}

pub open spec fn same_admission_origin_result(
    expected: AdmissionAgentOrigin, actual: AdmissionAgentOrigin, result: bool,
) -> bool {
    use AdmissionAgentOrigin::*;
    result == match (expected, actual) {
        (Manual, Manual) => true,
        (Lifecycle(a), Lifecycle(b)) => a@ == b@,
        (WorkspaceProfile(a), WorkspaceProfile(b)) => a == b,
        (Trigger(t, l), Trigger(u, m)) => t@ == u@ && l@ == m@,
        _ => false,
    }
}

pub open spec fn admitted_agent_lineage_result(
    expected: AdmissionAgentParent, agent: AdmissionAgentIdentity,
    receipt: Option<AdmissionAgentReceipt>, origin: AdmissionAgentOrigin, key: &str, result: bool,
) -> bool {
    let parent = expected.owner@ == agent.owner@ &&
        expected.sandbox is Some && expected.sandbox->0@ == agent.sandbox@ &&
        expected.workspace is Some && expected.workspace->0@ == agent.workspace@;
    let bound = receipt is Some && {
        let row = receipt->0;
        row.agent is Some && row.agent->0@ == agent.id@ &&
        row.sandbox is Some && row.sandbox->0@ == agent.sandbox@
    };
    let direct = receipt is None && key@ == agent.key@ &&
        same_admission_origin_result(origin, agent.origin, true);
    result == (parent && (bound || direct))
}

pub open spec fn require_admitted_agent_result<T, E>(
    receipt: bool, observed: Option<T>, missing: E, result: Result<Option<T>, E>,
) -> bool {
    let lost = receipt && observed is None;
    &&& (result == Err(missing)) == lost
    &&& (result == Ok(observed)) == !lost
}
}
