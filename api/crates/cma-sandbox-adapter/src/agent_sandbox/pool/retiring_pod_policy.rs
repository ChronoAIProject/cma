//! Decisions for an optional early stop of a permanently retiring Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retiring_pod_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRE_GRACE_SECONDS: u32 = 15;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PodOwner<'a> {
    pub controller: Option<bool>,
    pub api_version: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitContainer<'a> {
    pub restart_policy: Option<&'a str>,
    pub lifecycle: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PodStopSpec<'a> {
    pub container_count: usize,
    pub runtime_name: Option<&'a str>,
    pub command: Option<&'a str>,
    pub lifecycle: bool,
    pub shared_process_namespace: bool,
    pub host_pid: bool,
    pub init_containers: &'a [InitContainer<'a>],
    pub grace_seconds: Option<u64>,
}

/// Require the exact Pod name, namespace and single controlling Sandbox owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_pod_owner_rule(namespace, name, uid, observed_namespace, observed_name, owner_count, owner, result),
))]
pub fn retiring_pod_owner_matches(
    namespace: &str,
    name: &str,
    uid: &str,
    observed_namespace: Option<&str>,
    observed_name: &str,
    owner_count: usize,
    owner: PodOwner<'_>,
) -> bool {
    observed_namespace == Some(namespace)
        && observed_name == name
        && owner_count == 1
        && owner.controller == Some(true)
        && owner.api_version == "agents.x-k8s.io/v1beta1"
        && owner.kind == "Sandbox"
        && owner.name == name
        && owner.uid == uid
}

/// Refuse shutdown hooks and restartable init containers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_init_container_rule(restart_policy, lifecycle, result),
))]
pub fn init_container_allows_shortening(restart_policy: Option<&str>, lifecycle: bool) -> bool {
    restart_policy != Some("Always") && !lifecycle
}

/// Every init container must lack both a restartable policy and a lifecycle hook.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_init_containers_rule(containers@, result),
))]
pub fn init_containers_allow_shortening(containers: &[InitContainer<'_>]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==>
            retiring_init_container_safe(#[trigger] containers@[i]),
    ))]
    for index in 0..containers.len() {
        let container = &containers[index];
        if !init_container_allows_shortening(container.restart_policy, container.lifecycle) {
            return false;
        }
    }
    true
}

/// Only the standard PID 1 Runtime has the bounded TERM drain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_pod_spec_rule(spec, supervisor, result),
))]
pub fn retiring_pod_spec_allows_shortening(spec: PodStopSpec<'_>, supervisor: &str) -> bool {
    spec.container_count == 1
        && spec.runtime_name == Some("runtime")
        && spec.command == Some(supervisor)
        && !spec.lifecycle
        && !spec.shared_process_namespace
        && !spec.host_pid
        && init_containers_allow_shortening(spec.init_containers)
        && match spec.grace_seconds {
            Some(seconds) => seconds > RETIRE_GRACE_SECONDS as u64,
            None => false,
        }
}

/// A retry may bring the stop forward only when both observations allow it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_stop_deadline_rule(deadline, deletion_grace, result),
))]
pub fn retiring_stop_deadline_allows_shortening(
    deadline: Option<(i64, i64)>,
    deletion_grace: Option<i64>,
) -> bool {
    match deadline {
        None => true,
        Some((deadline, now)) => {
            (deadline as i128) - (now as i128) > RETIRE_GRACE_SECONDS as i128
                && match deletion_grace {
                    Some(seconds) => seconds > RETIRE_GRACE_SECONDS as i64,
                    None => false,
                }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetiringStopErrorAction {
    Skip,
    Changed,
    Kubernetes,
}

/// Missing read results are handled by the caller; only specific API statuses are optional.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retiring_stop_error_rule(code, deleting, result),
))]
pub fn retiring_stop_error_action(code: Option<u16>, deleting: bool) -> RetiringStopErrorAction {
    if code == Some(403) || (deleting && code == Some(404)) {
        RetiringStopErrorAction::Skip
    } else if deleting && matches!(code, Some(409 | 412)) {
        RetiringStopErrorAction::Changed
    } else {
        RetiringStopErrorAction::Kubernetes
    }
}

/// Both observed Kubernetes fence tokens must be present and nonempty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    fenced_delete_token_rule(token, result),
))]
pub fn fenced_delete_token_present(token: Option<&str>) -> bool {
    match token {
        Some(token) => !token.is_empty(),
        None => false,
    }
}
