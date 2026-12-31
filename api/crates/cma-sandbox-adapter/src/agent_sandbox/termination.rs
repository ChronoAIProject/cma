//! Read exact owned runtime termination evidence during loss recovery.

use cma_sandbox_contract::runtime::RuntimeTermination;
use k8s_openapi::api::core::v1::Pod;
use kube::Api;

use super::{
    target_startup_policy::startup_runtime_index, termination_policy::runtime_termination_evidence,
};

// formal: core — Read one Pod through kube and apply the caller's existing ownership check before qualifying its termination. | agent_sandbox::termination_policy::runtime_termination_evidence
pub async fn read_runtime_termination(
    pods: &Api<Pod>,
    name: &str,
    owned: impl FnOnce(&Pod) -> bool,
) -> Result<Option<RuntimeTermination>, kube::Error> {
    let Some(pod) = pods.get_opt(name).await? else {
        return Ok(None);
    };
    if !owned(&pod) {
        return Ok(None);
    }
    Ok(termination(&pod))
}

// formal: core — Select the first exact runtime name and preserve the selected Kubernetes finish time. | agent_sandbox::termination_policy::runtime_termination_evidence
fn termination(pod: &Pod) -> Option<RuntimeTermination> {
    let statuses = pod.status.as_ref()?.container_statuses.as_ref()?;
    let names: Vec<_> = statuses
        .iter()
        .map(|container| container.name.as_str())
        .collect();
    let runtime = &statuses[startup_runtime_index(&names)?];
    let current = runtime
        .state
        .as_ref()
        .and_then(|state| state.terminated.as_ref())
        .map(|evidence| (evidence.reason.as_deref(), evidence.finished_at.as_ref()));
    let previous = runtime
        .last_state
        .as_ref()
        .and_then(|state| state.terminated.as_ref())
        .map(|evidence| (evidence.reason.as_deref(), evidence.finished_at.as_ref()));
    let (out_of_memory, finished_at) = runtime_termination_evidence(current, previous)?;
    Some(RuntimeTermination {
        out_of_memory,
        finished_at: finished_at.0.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pod(reason: &str, name: &str, last: bool) -> Pod {
        let terminated = json!({"terminated": {"exitCode":137,"reason":reason,"finishedAt":"2026-10-16T09:00:00Z"}});
        let mut container = json!({"name":name,"image":"example","imageID":"example","ready":false,"restartCount":1});
        container[if last { "lastState" } else { "state" }] = terminated;
        serde_json::from_value(json!({"status":{"containerStatuses":[container]}})).unwrap()
    }

    #[test]
    fn only_explicit_oom_evidence_from_the_runtime_counts() {
        for last in [true, false] {
            assert!(
                termination(&pod("OOMKilled", "runtime", last))
                    .unwrap()
                    .out_of_memory
            );
            assert!(
                !termination(&pod("Error", "runtime", last))
                    .unwrap()
                    .out_of_memory
            );
            assert!(termination(&pod("OOMKilled", "sidecar", last)).is_none());
        }
        assert!(termination(&Pod::default()).is_none());
    }
}
