//! Provider evidence and CAS suspension for the original no-Agent recovery path.
use std::{future::Future, time::Duration};

use k8s_openapi::api::core::v1::{ContainerStatus, Pod};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde::Serialize;
use serde_json::json;

use super::{
    nonexecuting_policy::{
        completed_init_allowed, contains_observation, ephemeral_exit_allowed,
        ephemeral_status_allowed, home_mount_matches, identifier_allowed, idle_reread_matches,
        inspectable_phase, inspection_mode, observed_image_matches, prior_exit_available,
        proof_length_allowed, proof_version, reported_container_matches, same_container_fields,
        same_mount_fields, same_optional_identifier, same_roster_length, single_runtime,
        stopped_container_allowed, stopped_exit_allowed, stopped_exit_source,
        suspension_evidence_matches, timestamps_ordered, unique_status_index, ContainerFields,
        ExitSource, MountFields,
    },
    startup_termination_policy::startup_has_ready_condition,
};

#[derive(Debug)]
pub enum InspectionError {
    Provider(kube::Error),
    Rejected(&'static str),
    Unavailable(&'static str),
}

// formal: no decision — Carry the fixed rejection detail across the typed port.
fn rejected(detail: &'static str) -> InspectionError {
    InspectionError::Rejected(detail)
}

// formal: no decision — Carry the fixed temporary failure detail across the typed port.
fn unavailable(detail: &'static str) -> InspectionError {
    InspectionError::Unavailable(detail)
}

pub struct InspectionTarget<'a> {
    pub name: &'a str,
    pub image: &'a str,
    pub storage: &'a str,
}

pub struct InspectionObservation<'a, I> {
    pub member: &'a DynamicObject,
    pub pod: &'a Pod,
    pub container_id: String,
    pub restart_count: i32,
    pub idle: Option<I>,
    pub version: u32,
    pub encoded_state: Vec<u8>,
}

// formal: blocked — Acquire the original Control permit and observe the exact retained provider evidence. | Kubernetes I/O, Tokio deadline and typed Layer 3 authority | Preserve parallel reads and error order, stopped before idle discovery, and fresh readback before evidence. | nonexecuting_tests::nonexecuting_proof_reads_original_graph_without_ready_exec_or_runtime_binding
pub async fn inspect_runtime<E, Permit, I, P>(
    pods: &Api<Pod>,
    target: InspectionTarget<'_>,
    acquire: impl Future<Output = Result<Permit, E>>,
    read_member: impl Future<Output = Result<DynamicObject, E>>,
    read_policy: impl Future<Output = Result<(), E>>,
    validate_member: impl FnOnce(&DynamicObject, Result<(), E>) -> Result<(), E>,
    owned: impl FnOnce(&Pod, &str, &str) -> bool,
    ready: impl FnOnce(&DynamicObject) -> bool,
    inspect_idle: impl AsyncFnOnce(&Pod, &DynamicObject) -> Result<Option<(String, i32, I)>, E>,
    read_fresh_member: impl Future<Output = Result<Option<DynamicObject>, E>>,
    build: impl FnOnce(InspectionObservation<'_, I>) -> Result<P, E>,
) -> Result<Option<P>, E>
where
    E: From<InspectionError>,
    I: Serialize,
    P: Serialize,
{
    let _permit = acquire.await?;
    tokio::time::timeout(Duration::from_secs(30), async {
        let (member, pod, policy) =
            tokio::join!(read_member, pods.get_opt(target.name), read_policy);
        let member = member?;
        validate_member(&member, policy)?;
        if !inspection_mode(
            member
                .data
                .pointer("/spec/operatingMode")
                .and_then(serde_json::Value::as_str),
        ) {
            return Ok(None);
        }
        let Some(pod) = pod.map_err(InspectionError::Provider)? else {
            return Ok(None);
        };
        let uid = member
            .uid()
            .ok_or_else(|| rejected("nonexecuting Sandbox UID missing"))?;
        if !owned(&pod, target.name, &uid) {
            return Ok(None);
        }
        let stopped = if ready(&member) {
            None
        } else {
            stopped_runtime(&pod, &member, target.image, target.storage)?
        };
        let (container_id, restart_count, idle) = if let Some((id, count)) = stopped {
            (id, count, None)
        } else if let Some((id, count, proof)) = inspect_idle(&pod, &member).await? {
            let fresh_pod = pods
                .get(&pod.name_any())
                .await
                .map_err(InspectionError::Provider)?;
            let fresh_member = read_fresh_member
                .await?
                .ok_or_else(|| unavailable("idle runtime disappeared"))?;
            if !idle_reread_matches(
                fresh_pod == pod,
                fresh_member.metadata.resource_version.as_deref(),
                member.metadata.resource_version.as_deref(),
            ) {
                return Err(rejected("idle runtime changed during process inspection").into());
            }
            (id, count, Some(proof))
        } else {
            return Ok(None);
        };

        // Existing version-1 receipts hash the two-element tuple.
        let version = proof_version(idle.is_some());
        let encoded_state = if version == 2 {
            serde_json::to_vec(&(&pod.spec, &pod.status, &idle))
        } else {
            serde_json::to_vec(&(&pod.spec, &pod.status))
        }
        .map_err(|_| rejected("nonexecuting Pod cannot be encoded"))?;
        let proof = build(InspectionObservation {
            member: &member,
            pod: &pod,
            container_id,
            restart_count,
            idle,
            version,
            encoded_state,
        })?;
        let encoded = serde_json::to_vec(&proof)
            .map_err(|_| rejected("nonexecuting proof cannot be encoded"))?;
        if !proof_length_allowed(encoded.len()) {
            return Err(rejected("nonexecuting proof exceeds its bound").into());
        }
        Ok(Some(proof))
    })
    .await
    .map_err(|_| unavailable("nonexecuting runtime inspection timed out"))?
}

// formal: blocked — Suspend only after revalidating the original complete evidence and write its observed CAS. | Kubernetes merge patch and typed receipt | Preserve desired rendering, proof comparison, original resourceVersion, UID and waiting order. | nonexecuting_tests::nonexecuting_suspension_uses_observed_cas_and_keeps_original_home
pub async fn suspend_runtime<E: From<InspectionError>, P: PartialEq>(
    sandboxes: &Api<DynamicObject>,
    name: &str,
    uid: &str,
    expected: &P,
    resource_version: impl FnOnce(&P) -> &str,
    desired: impl Future<Output = Result<DynamicObject, E>>,
    inspect: impl Future<Output = Result<Option<P>, E>>,
    wait: impl AsyncFnOnce(&DynamicObject) -> Result<(), E>,
) -> Result<(), E> {
    // Rendering must finish before observing again. Never adopt a newer RV.
    let mut desired = desired.await?;
    let evidence_equality = inspect.await?.as_ref().map(|observed| observed == expected);
    if !suspension_evidence_matches(evidence_equality) {
        return Err(rejected("nonexecuting runtime evidence changed before suspension").into());
    }
    let patch = json!({"metadata": {"uid": uid, "resourceVersion": resource_version(expected)},
                       "spec": {"operatingMode": "Suspended"}});
    sandboxes
        .patch(name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .map_err(InspectionError::Provider)?;
    desired.data["spec"]["operatingMode"] = json!("Suspended");
    wait(&desired).await
}

// formal: blocked — Preserve the exact nonempty provider field, byte limit and Unicode control refusal. | Unicode control classification | Apply the rule to the original bytes and character observation. | nonexecuting_tests::nonexecuting_proof_rejects_execution_uncertainty_and_foreign_authority
pub fn identifier(value: Option<String>) -> Result<String, InspectionError> {
    value
        .filter(|value| {
            let controls: Vec<_> = value.chars().map(char::is_control).collect();
            identifier_allowed(value.len(), contains_observation(&controls, true))
        })
        .ok_or_else(|| rejected("nonexecuting provider identity missing"))
}

// formal: blocked — Qualify the single runtime and original Home before trusting container status. | Kubernetes Pod structure and Serde template decoding | Preserve missing status, stopped ephemeral inspection, expected template decoding and initializer qualification order. | nonexecuting_tests::nonexecuting_proof_rejects_execution_uncertainty_and_foreign_authority
pub fn validated_runtime_container<'a>(
    pod: &'a Pod,
    member: &kube::api::DynamicObject,
    image: &str,
    storage: &str,
) -> Result<Option<&'a ContainerStatus>, InspectionError> {
    let Some(status) = &pod.status else {
        return Ok(None);
    };
    if !inspectable_phase(
        pod.metadata.deletion_timestamp.is_some(),
        status.phase.as_deref(),
    ) {
        return Ok(None);
    }
    let spec = pod
        .spec
        .as_ref()
        .ok_or_else(|| rejected("nonexecuting Pod spec missing"))?;
    let single = single_runtime(
        spec.containers.len(),
        spec.containers
            .first()
            .map(|container| container.name.as_str()),
    );
    if contains_observation(&[single, stopped_ephemeral_containers(pod)], false) {
        return Ok(None);
    }
    let expected: k8s_openapi::api::core::v1::Container = serde_json::from_value(
        member
            .data
            .pointer("/spec/podTemplate/spec/containers/0")
            .cloned()
            .ok_or_else(|| rejected("nonexecuting runtime container missing"))?,
    )
    .map_err(|_| rejected("nonexecuting runtime container invalid"))?;
    let actual = &spec.containers[0];
    let home_matches: Vec<_> = spec
        .volumes
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|volume| {
            home_mount_matches(
                &volume.name,
                volume
                    .persistent_volume_claim
                    .as_ref()
                    .map(|claim| (claim.claim_name.as_str(), claim.read_only)),
                storage,
            )
        })
        .collect();
    if contains_observation(
        &[
            observed_image_matches(actual.image.as_deref(), image),
            same_container(actual, &expected),
            contains_observation(&home_matches, true),
        ],
        false,
    ) {
        return Err(rejected(
            "nonexecuting Pod differs from its original runtime or home",
        ));
    }
    let expected_init: Vec<k8s_openapi::api::core::v1::Container> = serde_json::from_value(
        member
            .data
            .pointer("/spec/podTemplate/spec/initContainers")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )
    .map_err(|_| rejected("nonexecuting runtime initializer invalid"))?;
    let init = spec.init_containers.as_deref().unwrap_or_default();
    let template_matches: Vec<_> = init
        .iter()
        .zip(&expected_init)
        .map(|(actual, expected)| same_container(actual, expected))
        .collect();
    if contains_observation(
        &[
            same_roster_length(init.len(), expected_init.len()),
            !contains_observation(&template_matches, false),
        ],
        false,
    ) {
        return Err(rejected(
            "nonexecuting Pod initializer differs from original authority",
        ));
    }
    let init_status = status
        .init_container_statuses
        .as_deref()
        .unwrap_or_default();
    if !same_roster_length(init.len(), init_status.len()) {
        return Ok(None);
    }
    let status_names: Vec<_> = init_status
        .iter()
        .map(|status| status.name.as_str())
        .collect();
    let completed: Vec<_> = init
        .iter()
        .map(|container| {
            unique_status_index(&status_names, &container.name, false)
                .is_some_and(|index| completed_init(&init_status[index]))
        })
        .collect();
    if contains_observation(&completed, false) {
        return Ok(None);
    }
    let containers = status.container_statuses.as_deref().unwrap_or_default();
    if !single_runtime(
        containers.len(),
        containers.first().map(|container| container.name.as_str()),
    ) {
        return Ok(None);
    }
    let container = &containers[0];
    Ok(Some(container))
}

// formal: blocked — Accept only qualified current or CrashLoopBackOff previous error evidence. | Kubernetes state and provider time comparison | Require the original Ready guard, real stopped status and matching process identity. | nonexecuting_tests::nonexecuting_proof_accepts_current_error_termination_without_waiting_state
fn stopped_runtime(
    pod: &Pod,
    member: &kube::api::DynamicObject,
    image: &str,
    storage: &str,
) -> Result<Option<(String, i32)>, InspectionError> {
    if pod
        .status
        .as_ref()
        .and_then(|s| s.conditions.as_ref())
        .is_some_and(|conditions| {
            let conditions: Vec<_> = conditions
                .iter()
                .map(|condition| (condition.type_.as_str(), condition.status.as_str()))
                .collect();
            startup_has_ready_condition(&conditions)
        })
    {
        return Ok(None);
    }
    let Some(container) = validated_runtime_container(pod, member, image, storage)? else {
        return Ok(None);
    };
    if !stopped_container_allowed(container.ready, container.started, container.restart_count) {
        return Ok(None);
    }
    let Some(state) = &container.state else {
        return Ok(None);
    };
    let source = stopped_exit_source(
        state.running.is_some(),
        state
            .waiting
            .as_ref()
            .map(|waiting| waiting.reason.as_deref()),
        state.terminated.is_some(),
        container.restart_count,
    );
    let terminated = match source {
        ExitSource::Current => state.terminated.as_ref(),
        ExitSource::Previous => container
            .last_state
            .as_ref()
            .filter(|state| {
                prior_exit_available(
                    state.running.is_some(),
                    state.waiting.is_some(),
                    state.terminated.is_some(),
                )
            })
            .and_then(|state| state.terminated.as_ref()),
        ExitSource::None => None,
    };
    let Some(terminated) = terminated else {
        return Ok(None);
    };
    if !stopped_exit_allowed(
        terminated.reason.as_deref(),
        terminated.exit_code,
        terminated.signal,
        terminated.started_at.is_some(),
        terminated.finished_at.is_some(),
        !timestamps_ordered(
            terminated.started_at.as_ref().map(provider_time),
            terminated.finished_at.as_ref().map(provider_time),
        ),
    ) {
        return Ok(None);
    }
    let container_id = identifier(
        terminated
            .container_id
            .clone()
            .or_else(|| container.container_id.clone()),
    )?;
    if !reported_container_matches(container.container_id.as_deref(), &container_id) {
        return Err(rejected("nonexecuting runtime container identity changed"));
    }
    Ok(Some((container_id, container.restart_count)))
}

// formal: blocked — Require matching completed evidence for every ephemeral container. | Kubernetes Pod and opaque time ordering | Use exact original names, status, timestamps and identifiers. | terminated_ephemeral_tests::completed_ephemeral_diagnostic_preserves_readonly_nonexecuting_proof
fn stopped_ephemeral_containers(pod: &Pod) -> bool {
    // Kubernetes never restarts ephemeral containers. The enclosing proof hashes
    // their terminal evidence and revalidates the Pod UID/version before suspension.
    let containers = pod
        .spec
        .as_ref()
        .and_then(|spec| spec.ephemeral_containers.as_deref())
        .unwrap_or_default();
    let statuses = pod
        .status
        .as_ref()
        .and_then(|status| status.ephemeral_container_statuses.as_deref())
        .unwrap_or_default();
    if !same_roster_length(containers.len(), statuses.len()) {
        return false;
    }
    let names: Vec<_> = containers
        .iter()
        .map(|container| container.name.as_str())
        .collect();
    let status_names: Vec<_> = statuses.iter().map(|status| status.name.as_str()).collect();
    let completed: Vec<_> = names
        .iter()
        .map(|name| {
            if unique_status_index(&names, name, true).is_none() {
                return false;
            }
            let Some(index) = unique_status_index(&status_names, name, true) else {
                return false;
            };
            let status = &statuses[index];
            if !ephemeral_status_allowed(
                false,
                status.ready,
                status.started,
                status.restart_count,
                status.last_state.as_ref().is_some_and(|state| {
                    state.running.is_some() || state.waiting.is_some() || state.terminated.is_some()
                }),
            ) {
                return false;
            }
            let Some(state) = &status.state else {
                return false;
            };
            let Some(terminated) = &state.terminated else {
                return false;
            };
            let exit_allowed = ephemeral_exit_allowed(
                state.running.is_some(),
                state.waiting.is_some(),
                terminated.started_at.is_some(),
                terminated.finished_at.is_some(),
                timestamps_ordered(
                    terminated.started_at.as_ref().map(provider_time),
                    terminated.finished_at.as_ref().map(provider_time),
                ),
            );
            !contains_observation(
                &[
                    exit_allowed,
                    identifier(terminated.container_id.clone()).is_ok(),
                    same_optional_identifier(
                        status.container_id.as_deref(),
                        terminated.container_id.as_deref(),
                    ),
                ],
                false,
            )
        })
        .collect();
    !contains_observation(&completed, false)
}

// formal: blocked — Carry the complete provider timestamp in comparison order. | Kubernetes Time and Jiff accessors | Carry full signed nanoseconds without truncation. | nonexecuting_tests::nonexecuting_proof_rejects_execution_uncertainty_and_foreign_authority
fn provider_time(time: &Time) -> i128 {
    time.0.as_nanosecond()
}

// formal: blocked — Project actual Kubernetes initializer status into the completion rule. | Kubernetes ContainerState | Keep recorded exit and finished observation. | nonexecuting_tests::nonexecuting_proof_rejects_execution_uncertainty_and_foreign_authority
fn completed_init(status: &ContainerStatus) -> bool {
    status.state.as_ref().is_some_and(|state| {
        completed_init_allowed(
            state.running.is_some(),
            state.waiting.is_some(),
            state
                .terminated
                .as_ref()
                .map(|exit| (exit.exit_code, exit.finished_at.is_some())),
        )
    })
}

// formal: blocked — Compare exactly the original container template fields. | Opaque Kubernetes env and mount types | Keep ordered env and mount comparison and API defaults. | nonexecuting_tests::nonexecuting_proof_accepts_api_omitted_empty_fields_and_false_mount_defaults
fn same_container(
    actual: &k8s_openapi::api::core::v1::Container,
    expected: &k8s_openapi::api::core::v1::Container,
) -> bool {
    let mounts = actual.volume_mounts.as_deref().unwrap_or_default();
    let expected_mounts = expected.volume_mounts.as_deref().unwrap_or_default();
    let container_matches = same_container_fields(
        container_fields(actual),
        container_fields(expected),
        actual.env.as_deref().unwrap_or_default() == expected.env.as_deref().unwrap_or_default(),
        actual.env_from.as_deref().unwrap_or_default()
            == expected.env_from.as_deref().unwrap_or_default(),
    );
    let mount_matches: Vec<_> = mounts
        .iter()
        .zip(expected_mounts)
        .map(|(actual, expected)| same_mount_fields(mount_fields(actual), mount_fields(expected)))
        .collect();
    !contains_observation(
        &[
            container_matches,
            same_roster_length(mounts.len(), expected_mounts.len()),
            !contains_observation(&mount_matches, false),
        ],
        false,
    )
}

// formal: blocked — Project exact container fields. | Rust Option and Kubernetes Container | Preserve the original ordered command and argument slices with empty defaults. | nonexecuting_tests::nonexecuting_proof_accepts_api_omitted_empty_fields_and_false_mount_defaults
fn container_fields(container: &k8s_openapi::api::core::v1::Container) -> ContainerFields<'_> {
    ContainerFields {
        name: &container.name,
        image: container.image.as_deref(),
        command: container.command.as_deref().unwrap_or_default(),
        args: container.args.as_deref().unwrap_or_default(),
    }
}

// formal: blocked — Project exact mount fields. | Rust Option and Kubernetes VolumeMount | Preserve the original false and empty defaults and the distinct propagation and recursive-read-only values. | nonexecuting_tests::nonexecuting_proof_accepts_api_omitted_empty_fields_and_false_mount_defaults
fn mount_fields(mount: &k8s_openapi::api::core::v1::VolumeMount) -> MountFields<'_> {
    MountFields {
        name: &mount.name,
        path: &mount.mount_path,
        read_only: mount.read_only.unwrap_or(false),
        sub_path: mount.sub_path.as_deref().unwrap_or_default(),
        sub_path_expr: mount.sub_path_expr.as_deref().unwrap_or_default(),
        propagation: mount.mount_propagation.as_deref(),
        recursive_read_only: mount.recursive_read_only.as_deref(),
    }
}
