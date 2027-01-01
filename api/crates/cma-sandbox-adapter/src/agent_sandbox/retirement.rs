//! Exact native retirement observations and provider socket qualification.
use std::future::Future;

use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod};
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    model_pod_binding::PodBinding,
    retirement_policy::{
        retirement_checks, retirement_has_version, retirement_identity_field_matches,
        retirement_identity_fields_match, retirement_member_absent, retirement_probe_allowed,
        retirement_receiver_matches, retirement_route, retirement_socket_result,
        retirement_volume_absence_allowed, RetirementReceiverFields,
    },
    runtime_exec_policy::relay_success_status,
};

#[derive(Debug)]
pub enum RetirementError {
    Provider(kube::Error),
    Rejected(&'static str),
    Unavailable(&'static str),
}

// formal: no decision — Carry the fixed retirement rejection text.
fn rejected(detail: &'static str) -> RetirementError {
    RetirementError::Rejected(detail)
}

// formal: no decision — Carry the fixed temporary retirement error.
fn unavailable(detail: &'static str) -> RetirementError {
    RetirementError::Unavailable(detail)
}

// formal: blocked — Read and qualify the original member Pod before projecting its binding. | Kubernetes optional named GET and foreign ownership projection | Preserve ownership, nonempty UID and binding validation order. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid
pub async fn probe_pod<E: From<RetirementError>>(
    pods: &Api<Pod>,
    object: &DynamicObject,
    qualify: impl FnOnce(Option<Pod>) -> Result<Pod, E>,
    binding: impl FnOnce(&Pod) -> Result<Option<PodBinding>, E>,
) -> Result<(String, Option<PodBinding>), E> {
    let pod = pods
        .get_opt(&object.name_any())
        .await
        .map_err(RetirementError::Provider)?;
    let pod = qualify(pod)?;
    let uid = pod
        .uid()
        .filter(|uid| !uid.is_empty())
        .ok_or_else(|| rejected("retirement Pod UID is missing"))?;
    Ok((uid, binding(&pod)?))
}

// formal: blocked — Admit the original retained PVC or the exact native absence case. | Kubernetes optional named GET and complete typed attachment projection | Refuse changed UID before reconstructing and comparing the same attachment. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::verified_retirement_refuses_changed_authority_without_provider_writes
pub async fn read_original_volume<E: From<RetirementError>>(
    claims: &Api<PersistentVolumeClaim>,
    name: &str,
    uid: &str,
    native: bool,
    runtime_present: bool,
    attachment_matches: impl FnOnce(&PersistentVolumeClaim) -> Result<bool, E>,
) -> Result<(), E> {
    let volume = claims
        .get_opt(name)
        .await
        .map_err(RetirementError::Provider)?;
    let Some(volume) = volume else {
        if retirement_volume_absence_allowed(native, runtime_present) {
            return Ok(());
        }
        return Err(unavailable("retirement home authority is missing").into());
    };
    if !retirement_identity_field_matches(volume.uid().as_deref(), uid) {
        return Err(rejected("retirement home UID changed").into());
    }
    if !attachment_matches(&volume)? {
        return Err(rejected("retirement home identity changed").into());
    }
    Ok(())
}

// formal: blocked — Read the exact non-deleting member before validating retirement authority. | Kubernetes member and typed authority callbacks | Preserve present, deletion, identity, Home and Pod order. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid
pub async fn probe_owned_member<E: From<RetirementError>>(
    member: impl Future<Output = Result<Option<DynamicObject>, E>>,
    validate_identity: impl AsyncFnOnce(&DynamicObject) -> Result<(), E>,
    validate_home: impl Future<Output = Result<(), E>>,
    probe: impl AsyncFnOnce(&DynamicObject) -> Result<(String, Option<PodBinding>), E>,
) -> Result<(String, Option<PodBinding>), E> {
    let object = member
        .await?
        .ok_or_else(|| unavailable("retirement runtime is absent"))?;
    if !retirement_probe_allowed(object.metadata.deletion_timestamp.is_some()) {
        return Err(unavailable("retirement runtime deletion is pending").into());
    }
    validate_identity(&object).await?;
    validate_home.await?;
    probe(&object).await
}

// formal: blocked — Revalidate retirement against the exact member, receiver and original Home before dispatch. | Kubernetes observations and original typed Claim and delete callbacks | Keep receiver checks, stopped Pod absence, native Claim deletion and exact foreground deletion in their original order. | retirement_policy_client::uid_only_retirement_requires_a_version_before_either_delete
pub async fn retire_exact<E, Read, Delete>(
    member: Read,
    receiver: Option<RetirementReceiverFields<'_>>,
    require_suspended: bool,
    validate_home: impl AsyncFnOnce(bool) -> Result<(), E>,
    validate_identity: impl AsyncFnOnce(&DynamicObject) -> Result<(), E>,
    read_uid: impl AsyncFnOnce(&DynamicObject) -> Result<String, E>,
    desired: impl AsyncFnOnce() -> Result<DynamicObject, E>,
    matches: impl FnOnce(&DynamicObject, &DynamicObject) -> Result<(), E>,
    prove_absent: impl Future<Output = Result<(), E>>,
    read_typed_receiver: impl Future<Output = Result<PodBinding, E>>,
    delete_claim: impl Future<Output = Result<(), E>>,
    delete_exact: impl FnOnce(Option<DynamicObject>) -> Delete,
) -> Result<(), E>
where
    E: From<RetirementError>,
    Read: Future<Output = Result<Option<DynamicObject>, E>>,
    Delete: Future<Output = Result<(), E>>,
{
    let object = member.await?;
    validate_home(object.is_some()).await?;
    let checks = retirement_checks(
        retirement_route(receiver),
        object.is_some(),
        require_suspended,
    );
    if let (true, Some(actual), Some(receiver)) = (checks.member_uid, object.as_ref(), receiver) {
        validate_identity(actual).await?;
        let observed = read_uid(actual).await?;
        if !retirement_identity_field_matches(Some(&observed), receiver.uid) {
            return Err(rejected("retirement receiver changed before deletion").into());
        }
        if checks.member_version
            && !retirement_has_version(actual.metadata.resource_version.as_deref())
        {
            return Err(rejected("missing retirement resource version").into());
        }
    }
    if let (true, Some(actual)) = (checks.member_spec, object.as_ref()) {
        let mut actual = actual.clone();
        let mut desired = desired().await?;
        if require_suspended {
            desired.data["spec"]["operatingMode"] = serde_json::json!("Suspended");
        }
        if checks.member_version
            && !retirement_has_version(actual.metadata.resource_version.as_deref())
        {
            return Err(rejected("missing retirement resource version").into());
        }
        // An accepted foreground delete is retried using its original UID.
        actual.metadata.deletion_timestamp = None;
        matches(&actual, &desired)?;
    }
    if checks.absent_pods {
        prove_absent.await?;
    }
    if let (true, Some(receiver)) = (checks.typed_receiver, receiver) {
        let binding = read_typed_receiver.await?;
        let observed = RetirementReceiverFields {
            uid: &binding.pod_uid,
            container_id: binding.runtime_container_id.as_deref(),
            restart_count: binding.runtime_restart_count,
        };
        if !retirement_receiver_matches(observed, receiver) {
            return Err(rejected("retirement receiver changed before deletion").into());
        }
    }
    delete_claim.await?;
    delete_exact(object).await
}

// formal: blocked — Observe complete retirement finality in its original order. | Original typed Home, Claim and Kubernetes absence callbacks | Require the exact member to be absent before and after the complete provider proof. | retirement_policy_client::retirement_finality_checks_the_member_again_after_other_absences
pub async fn verify_retired<E, Read, Wait>(
    validate_home: impl Future<Output = Result<(), E>>,
    mut read_member: impl FnMut() -> Read,
    wait_member: Wait,
    wait_claim: impl Future<Output = Result<(), E>>,
    prove_volumes: impl Future<Output = Result<(), E>>,
) -> Result<(), E>
where
    E: From<RetirementError>,
    Read: Future<Output = Result<Option<DynamicObject>, E>>,
    Wait: Future<Output = Result<(), E>>,
{
    validate_home.await?;
    if !retirement_member_absent(read_member().await?.is_some()) {
        return Err(unavailable("retiring runtime is still present").into());
    }
    wait_member.await?;
    wait_claim.await?;
    prove_volumes.await?;
    if !retirement_member_absent(read_member().await?.is_some()) {
        return Err(unavailable("runtime appeared during finality observation").into());
    }
    Ok(())
}

// formal: blocked — Compare the same member name/UID and projected annotation values. | Kubernetes metadata and Layer 3 authoritative values | Preserve exact comparison of all retained identity fields. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::verified_retirement_refuses_changed_authority_without_provider_writes
pub fn retirement_identity_matches(
    object: &DynamicObject,
    name: &str,
    uid: &str,
    sandbox_id: &str,
    generation: &str,
    home: &str,
    requested_home: Option<&str>,
) -> bool {
    let annotations = object.annotations();
    retirement_identity_fields_match(
        (
            &object.name_any(),
            object.uid().as_deref(),
            annotations.get("cma/sandbox").map(String::as_str),
            annotations
                .get("cma/runtime-generation")
                .map(String::as_str),
            annotations.get("cma/home-identity").map(String::as_str),
            requested_home,
        ),
        (name, uid, sandbox_id, generation, home),
    )
}

// formal: blocked — Read the fixed uncredentialed loopback probe from the original Pod. | Kubernetes AttachedProcess and Tokio bounded read | Require the original Success result before the exact two-byte response. | agent_sandbox::pool::native_home_tests::retirement_finality_tests::unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid
pub async fn loopback_unavailable(
    pods: &Api<Pod>,
    pod_name: &str,
) -> Result<bool, RetirementError> {
    use kube::api::AttachParams;
    use tokio::io::AsyncReadExt as _;

    // The streamed transport may hide a refused loopback connection behind a
    // generic relay error. This fixed command carries no request or credentials.
    let command = [
        cma_runtime_wire::runtime_control_relay::PROGRAM,
        "-I",
        "-u",
        "-c",
        "import socket\ntry:\n with socket.create_connection(('127.0.0.1',9090),timeout=1): print('0')\nexcept (ConnectionRefusedError,ConnectionResetError,TimeoutError): print('1')",
    ];
    let mut exec = pods
        .exec(
            pod_name,
            command,
            &AttachParams::default()
                .container("runtime")
                .stdout(true)
                .stderr(false),
        )
        .await
        .map_err(RetirementError::Provider)?;
    let mut bytes = Vec::new();
    exec.stdout()
        .ok_or_else(|| unavailable("retirement socket probe did not open"))?
        .take(3)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| unavailable("retirement socket probe was interrupted"))?;
    let status = exec
        .take_status()
        .ok_or_else(|| unavailable("retirement socket probe status missing"))?;
    if !relay_success_status(
        status
            .await
            .as_ref()
            .and_then(|status| status.status.as_deref()),
    ) {
        return Err(unavailable("retirement socket probe did not complete"));
    }
    retirement_socket_result(&bytes)
        .ok_or_else(|| rejected("retirement socket probe response is invalid"))
}
