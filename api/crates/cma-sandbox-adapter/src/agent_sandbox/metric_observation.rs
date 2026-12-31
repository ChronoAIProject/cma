//! Namespace-confined direct GET observation. Never adopts, mounts or executes.
use super::{metric_policy::*, model_pod_binding::PodBinding};
use k8s_openapi::api::core::v1::{Container, Pod};
use kube::{api::DynamicObject, Api, ResourceExt};
use std::future::Future;

#[derive(Clone, Debug)]
pub struct MetricIdentity {
    pub namespace: String,
    pub deployment: String,
    pub native_sandbox_uid: String,
    pub claim_uid: String,
    pub pvc_name: String,
    pub pvc_uid: String,
    pub runtime: Option<MetricRuntime>,
}
#[derive(Clone, Debug)]
pub struct MetricRuntime {
    pub pod: PodBinding,
    pub generation: u64,
    pub cpu_limit_cores: Option<f64>,
    pub memory_limit_bytes: Option<f64>,
}

// formal: blocked — Keep a verified Home even when the optional runtime read fails or times out. | Tokio time and original Home and runtime callbacks | The five-second outer budget includes Home validation; the optional runtime has its own two seconds. | native_metrics::metric_identity_retains_home_on_runtime_refusal
pub async fn metric_identity<H, E>(
    home: impl Future<Output = Result<(MetricIdentity, DynamicObject), E>>,
    runtime: Option<(H, u64)>,
    observe: impl AsyncFnOnce(&DynamicObject, H, u64) -> Result<MetricRuntime, E>,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<MetricIdentity, E> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let (mut identity, member) = home.await?;
        if let Some((handle, generation)) = runtime {
            identity.runtime = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                observe(&member, handle, generation),
            )
            .await
            .ok()
            .and_then(Result::ok);
        }
        Ok(identity)
    })
    .await
    .map_err(|_| unavailable("metric identity observation timed out"))?
}

// formal: blocked — Read the exact named runtime after the retained Home is verified. | kube GET, original ownership and binding ports | Preserve status lookup, annotation check, single-container and storage order. | native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
pub async fn metric_runtime<E>(
    pods: &Api<Pod>,
    member: &DynamicObject,
    sandbox_id: &str,
    generation: u64,
    storage_reference: &str,
    verify: impl FnOnce() -> Result<(), E>,
    owned: impl FnOnce(&Pod, &str) -> bool,
    bind: impl FnOnce(&DynamicObject, &Pod) -> Result<PodBinding, E>,
    api_error: impl FnOnce(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<MetricRuntime, E> {
    let name = member.name_any();
    verify()?;
    let annotations = member.annotations();
    if !metric_assignment(
        annotations.get("cma/sandbox").map(String::as_str),
        sandbox_id,
        annotations
            .get("cma/runtime-generation")
            .map(String::as_str),
        &generation.to_string(),
    ) {
        return Err(rejected(
            "metric runtime assignment does not match persisted authority",
        ));
    }
    let Some(pod) = pods.get_opt(&name).await.map_err(api_error)? else {
        return Err(unavailable("metric runtime Pod absent"));
    };
    if !owned(&pod, &name) {
        return Err(unavailable("metric runtime Pod absent"));
    }
    let binding = bind(member, &pod)?;
    if !metric_incarnation(
        binding.runtime_container_id.as_deref(),
        binding.runtime_restart_count,
    ) {
        return Err(rejected("metric runtime incarnation absent"));
    }
    let spec = pod
        .spec
        .as_ref()
        .ok_or_else(|| rejected("metric Pod spec absent"))?;
    if !metric_single_runtime(
        spec.containers.len(),
        spec.containers.first().map(|c| c.name.as_str()),
    ) || !spec.volumes.iter().flatten().any(|volume| {
        metric_home_volume(
            &volume.name,
            volume
                .persistent_volume_claim
                .as_ref()
                .map(|pvc| pvc.claim_name.as_str()),
            storage_reference,
        )
    }) {
        return Err(rejected("unsupported metric container or home cohort"));
    }
    let (cpu_limit_cores, memory_limit_bytes) = limits(&spec.containers[0]);
    Ok(MetricRuntime {
        pod: binding,
        generation,
        cpu_limit_cores,
        memory_limit_bytes,
    })
}

// formal: blocked — Read only the two original optional Kubernetes container limits. | Kubernetes ResourceRequirements and BTreeMap | Use the runtime limits and preserve absent and unsupported quantities. | native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
pub(super) fn limits(container: &Container) -> (Option<f64>, Option<f64>) {
    let limits = container
        .resources
        .as_ref()
        .and_then(|resources| resources.limits.as_ref());
    (
        limits
            .and_then(|map| map.get("cpu"))
            .and_then(|value| quantity(&value.0)),
        limits
            .and_then(|map| map.get("memory"))
            .and_then(|value| quantity(&value.0)),
    )
}

// formal: blocked — Convert the exact observed resource bytes to an optional positive finite metric. | Rust f64 parsing, multiplication and string suffix matching | Keep the original ordered eight factors and qualify the converted bits before publication. | native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
pub(super) fn quantity(value: &str) -> Option<f64> {
    let (number, multiplier) = [
        ("Ki", 1024.),
        ("Mi", 1_048_576.),
        ("Gi", 1_073_741_824.),
        ("Ti", 1_099_511_627_776.),
        ("m", 0.001),
        ("k", 1000.),
        ("M", 1_000_000.),
        ("G", 1_000_000_000.),
    ]
    .into_iter()
    .find_map(|(suffix, m)| value.strip_suffix(suffix).map(|v| (v, m)))
    .unwrap_or((value, 1.));
    number
        .parse::<f64>()
        .ok()
        .map(|v| v * multiplier)
        .filter(|v| metric_positive_finite(v.to_bits()))
}
#[cfg(test)]
mod tests {
    #[test]
    fn limits_preserve_units_and_refuse_unknown_denominators() {
        assert_eq!(super::quantity("2000m"), Some(2.));
        assert_eq!(super::quantity("8Gi"), Some(8_589_934_592.));
        for v in ["0", "-2", "NaN", "unknown"] {
            assert_eq!(super::quantity(v), None);
        }
    }
}
