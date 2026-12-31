use cma_sandbox_adapter::retiring_pod_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_owner() {
    let exact = PodOwner {
        controller: Some(true), api_version: "agents.x-k8s.io/v1beta1",
        kind: "Sandbox", name: "sandbox", uid: "uid",
    };
    let original = retiring_pod_owner_matches("ns", "sandbox", "uid", Some("ns"), "sandbox", 1, exact);
    let stale = PodOwner {
        controller: Some(true), api_version: "agents.x-k8s.io/v1beta1",
        kind: "Sandbox", name: "sandbox", uid: "old-uid",
    };
    let foreign = retiring_pod_owner_matches("ns", "sandbox", "uid", Some("ns"), "sandbox", 1, stale);
    assert(original && !foreign); // checks retiring_pod_owner_rule with retiring_pod::check_owner in retiring_pod_owner_requires_exact_observations
}

pub fn check_init_container() {
    let ordinary = init_container_allows_shortening(None, false);
    let restartable = init_container_allows_shortening(Some("Always"), false);
    let hook = init_container_allows_shortening(None, true);
    assert(ordinary && !restartable && !hook); // checks retiring_init_container_rule with retiring_pod::check_init_container in retiring_pod_init_container_requires_exact_observations
}

pub fn check_init_containers(containers: &[InitContainer<'_>]) {
    let actual = init_containers_allow_shortening(containers);
    let ghost all_safe = forall |index: int| 0 <= index < containers@.len() ==> {
        let observed = #[trigger] containers@[index];
        !observed.lifecycle
            && (observed.restart_policy is Some ==> observed.restart_policy->Some_0@ != "Always"@)
    };
    let safe = InitContainer { restart_policy: None, lifecycle: false };
    let restartable = InitContainer { restart_policy: Some("Always"), lifecycle: false };
    let hooked = InitContainer { restart_policy: Some("Never"), lifecycle: true };
    let empty = init_containers_allow_shortening(&[]);
    let two_safe = init_containers_allow_shortening(&[safe, safe]);
    let with_restart = init_containers_allow_shortening(&[safe, restartable]);
    let with_hook = init_containers_allow_shortening(&[safe, hooked]);
    assert(actual == all_safe && empty && two_safe && !with_restart && !with_hook); // checks retiring_init_containers_rule with retiring_pod::check_init_containers in retiring_stop_only_deletes_the_eligible_pod_with_observed_fences
}

pub fn check_pod_spec() {
    let standard = PodStopSpec {
        container_count: 1, runtime_name: Some("runtime"), command: Some("/supervisor"),
        lifecycle: false, shared_process_namespace: false, host_pid: false,
        init_containers: &[], grace_seconds: Some(16),
    };
    let too_short = PodStopSpec { grace_seconds: Some(15), ..standard };
    let allowed = retiring_pod_spec_allows_shortening(standard, "/supervisor");
    let refused = retiring_pod_spec_allows_shortening(too_short, "/supervisor");
    assert(allowed && !refused); // checks retiring_pod_spec_rule with retiring_pod::check_pod_spec in retiring_pod_pod_spec_requires_exact_observations
}

pub fn check_deadline() {
    let latest = retiring_stop_deadline_allows_shortening(Some((115, 100)), Some(30));
    let longer = retiring_stop_deadline_allows_shortening(Some((116, 100)), Some(30));
    let absent = retiring_stop_deadline_allows_shortening(None, None);
    let absent_grace = retiring_stop_deadline_allows_shortening(Some((116, 100)), None);
    assert(!latest && longer && absent && !absent_grace); // checks retiring_stop_deadline_rule with retiring_pod::check_deadline in retiring_pod_deadline_requires_exact_observations
}

pub fn check_api_result() {
    let read = retiring_stop_error_action(Some(412), false);
    let delete = retiring_stop_error_action(Some(412), true);
    let forbidden = retiring_stop_error_action(Some(403), false);
    assert(read is Kubernetes && delete is Changed && forbidden is Skip); // checks retiring_stop_error_rule with retiring_pod::check_api_result in retiring_pod_api_result_requires_exact_observations
}

pub fn check_fence() {
    let present = fenced_delete_token_present(Some("revision"));
    let empty = fenced_delete_token_present(Some(""));
    let missing = fenced_delete_token_present(None);
    proof {
        reveal_strlit("revision");
        reveal_strlit("");
        assert("revision"@.len() == 8);
        assert(""@.len() == 0);
    }
    assert(present && !empty && !missing); // checks fenced_delete_token_rule with retiring_pod::check_fence in retiring_pod_fence_requires_exact_observations
}

}
