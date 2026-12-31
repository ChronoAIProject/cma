use cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    Api, ResourceExt,
};
use serde_json::Value;

use super::retiring_pod_policy::{
    fenced_delete_token_present, init_container_allows_shortening, retiring_pod_owner_matches,
    retiring_pod_spec_allows_shortening, retiring_stop_deadline_allows_shortening,
    retiring_stop_error_action, PodOwner, PodStopSpec, RetiringStopErrorAction,
    RETIRE_GRACE_SECONDS,
};

#[derive(Debug)]
pub enum RetiringPodError {
    MissingUid,
    MissingResourceVersion,
    Changed,
    Kubernetes(kube::Error),
}

// formal: core — Use the exact observed controller and pod properties before shortening a fenced stop. | agent_sandbox::pool::retiring_pod_policy::retiring_pod_owner_matches
pub async fn stop_retiring_pod(
    pods: &Api<DynamicObject>,
    namespace: &str,
    member_name: &str,
    member_uid: &str,
) -> Result<(), RetiringPodError> {
    let pod = match pods.get_opt(member_name).await {
        Ok(Some(pod)) => pod,
        Ok(None) => return Ok(()),
        Err(error) => return stop_error(error, false),
    };
    let owners = pod.owner_references();
    let Some(owner) = owners.first() else {
        return Ok(());
    };
    if !retiring_pod_owner_matches(
        namespace,
        member_name,
        member_uid,
        pod.metadata.namespace.as_deref(),
        &pod.name_any(),
        owners.len(),
        PodOwner {
            controller: owner.controller,
            api_version: &owner.api_version,
            kind: &owner.kind,
            name: &owner.name,
            uid: &owner.uid,
        },
    ) || !can_shorten(&pod.data["spec"])
    {
        return Ok(());
    }
    let deadline = pod.metadata.deletion_timestamp.as_ref().map(|value| {
        (
            value.0.as_second(),
            time::OffsetDateTime::now_utc().unix_timestamp(),
        )
    });
    if !retiring_stop_deadline_allows_shortening(
        deadline,
        pod.metadata.deletion_grace_period_seconds,
    ) {
        return Ok(());
    }
    let mut params = foreground_delete_params(&pod)?;
    params.grace_period_seconds = Some(RETIRE_GRACE_SECONDS);
    match pods.delete(member_name, &params).await {
        Ok(_) => Ok(()),
        Err(error) => stop_error(error, true),
    }
}

// formal: core — Project the exact container list and runtime fields into the grace rule. | agent_sandbox::pool::retiring_pod_policy::retiring_pod_spec_allows_shortening
fn can_shorten(spec: &Value) -> bool {
    let Some(containers) = spec["containers"].as_array() else {
        return false;
    };
    let Some(runtime) = containers.first() else {
        return false;
    };
    retiring_pod_spec_allows_shortening(
        PodStopSpec {
            container_count: containers.len(),
            runtime_name: runtime["name"].as_str(),
            command: runtime.pointer("/command/0").and_then(Value::as_str),
            lifecycle: !runtime["lifecycle"].is_null(),
            shared_process_namespace: spec["shareProcessNamespace"] == true,
            host_pid: spec["hostPID"] == true,
            init_containers_safe: spec["initContainers"].as_array().is_none_or(|containers| {
                containers.iter().all(|container| {
                    init_container_allows_shortening(
                        container["restartPolicy"].as_str(),
                        !container["lifecycle"].is_null(),
                    )
                })
            }),
            grace_seconds: spec["terminationGracePeriodSeconds"].as_u64(),
        },
        DEFAULT_SUPERVISOR_PROGRAM,
    )
}

// formal: core — Keep both observed fence tokens in the foreground delete request. | agent_sandbox::pool::retiring_pod_policy::fenced_delete_token_present
pub fn foreground_delete_params(obj: &DynamicObject) -> Result<DeleteParams, RetiringPodError> {
    let uid = obj
        .uid()
        .filter(|value| fenced_delete_token_present(Some(value)))
        .ok_or(RetiringPodError::MissingUid)?;
    let resource_version = obj
        .resource_version()
        .filter(|value| fenced_delete_token_present(Some(value)))
        .ok_or(RetiringPodError::MissingResourceVersion)?;
    Ok(DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..DeleteParams::default()
    })
}

// formal: core — Translate only the selected API status for the operation that produced it. | agent_sandbox::pool::retiring_pod_policy::retiring_stop_error_action
fn stop_error(error: kube::Error, deleting: bool) -> Result<(), RetiringPodError> {
    let code = match &error {
        kube::Error::Api(status) => Some(status.code),
        _ => None,
    };
    match retiring_stop_error_action(code, deleting) {
        RetiringStopErrorAction::Skip => Ok(()),
        RetiringStopErrorAction::Changed => Err(RetiringPodError::Changed),
        RetiringStopErrorAction::Kubernetes => Err(RetiringPodError::Kubernetes(error)),
    }
}
