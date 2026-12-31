use cma_sandbox_adapter::termination_policy::runtime_termination_evidence;
use vstd::prelude::*;

verus! {

pub fn runtime_termination_prefers_current() {
    let now = 8u64;
    let before = 3u64;
    let prior = Some((Some("OOMKilled"), Some(&before)));
    let current = runtime_termination_evidence(Some((Some("Error"), Some(&now))), prior);
    let unfinished = runtime_termination_evidence(Some((Some("Error"), None)), prior);
    let recovered = runtime_termination_evidence(None, prior);
    let unknown = runtime_termination_evidence(Some((None, Some(&now))), None);
    assert(current == Some((false, &now)) && unfinished is None && recovered == Some((true, &before)) && unknown == Some((false, &now))); // checks runtime_termination_rule with runtime_termination::runtime_termination_prefers_current in runtime_termination_requires_owned_pod_and_current_finish
}

}
