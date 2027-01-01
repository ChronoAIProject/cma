//! Read the exact assigned Sandbox and Pod of a qualified native Claim.

use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, Api, ResourceExt};
use std::future::Future;

use super::model_records::NativePoolClaim;
use super::pool_claim_guard_policy::pool_claim_guard_owned_pod;

pub enum PoolClaimGuardError<E> {
    Provider(kube::Error),
    Authority(E),
    Unassigned,
    PodUnavailable,
    MalformedPod,
}

// formal: blocked — Take one qualified Claim and Pod observation without granting replacement authority. | Kubernetes DynamicObject, Serde JSON and original member and Pod validators | Start exact reads together; apply member authority before consuming the Pod reply. Only the exact owned Pod reaches sampling. | pool_claim_guard::native_claim_guard_uses_original_assignment_before_pod
pub async fn observe_pool_claim<Request, T, E, Read>(
    members: &Api<DynamicObject>,
    pods: &Api<DynamicObject>,
    claim: Read,
    member_owned: impl FnOnce(&DynamicObject, &NativePoolClaim<Request>) -> Result<(), E>,
    pod_owned: impl FnOnce(&Pod, &str, &str) -> bool,
    sample: impl FnOnce(&DynamicObject, &Pod) -> Result<T, E>,
) -> Result<T, PoolClaimGuardError<E>>
where
    Read: Future<Output = Result<NativePoolClaim<Request>, E>>,
{
    let current = claim.await.map_err(PoolClaimGuardError::Authority)?;
    let name = current
        .sandbox_name
        .as_deref()
        .ok_or(PoolClaimGuardError::Unassigned)?;
    let (member, pod) = tokio::join!(members.get(name), pods.get_opt(name));
    let member = member.map_err(PoolClaimGuardError::Provider)?;
    member_owned(&member, &current).map_err(PoolClaimGuardError::Authority)?;
    let value = pod
        .map_err(PoolClaimGuardError::Provider)?
        .ok_or(PoolClaimGuardError::PodUnavailable)?;
    let uid = member.uid().expect("member ownership validated UID");
    let pod: Pod = serde_json::from_value(
        serde_json::to_value(value).map_err(|_| PoolClaimGuardError::MalformedPod)?,
    )
    .map_err(|_| PoolClaimGuardError::MalformedPod)?;
    let pod = pool_claim_guard_owned_pod(pod_owned(&pod, name, &uid), pod)
        .ok_or(PoolClaimGuardError::PodUnavailable)?;
    sample(&member, &pod).map_err(PoolClaimGuardError::Authority)
}
