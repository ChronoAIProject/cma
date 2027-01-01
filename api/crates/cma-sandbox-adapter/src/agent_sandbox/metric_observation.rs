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
pub async fn metric_identity<H, E, Observation>(
    home: impl Future<Output = Result<(MetricIdentity, DynamicObject), E>>,
    runtime: Option<(H, u64)>,
    observe: impl FnOnce(DynamicObject, H, u64) -> Observation,
    unavailable: impl FnOnce(&str) -> E,
) -> Result<MetricIdentity, E>
where
    Observation: Future<Output = Result<MetricRuntime, E>>,
{
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let (mut identity, member) = home.await?;
        let observed = match runtime {
            Some((handle, generation)) => Some(
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    observe(member, handle, generation),
                )
                .await,
            ),
            None => None,
        };
        identity.runtime = metric_runtime_outcome(identity.runtime, observed);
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

// formal: blocked — Convert the exact observed resource bytes to an optional positive finite metric. | Rust UTF-8 slicing and f64 parsing and arithmetic | Use the checked byte prefix and scale and qualify the converted bits. | metric_observation::tests::limits_preserve_units_and_refuse_unknown_denominators
pub(super) fn quantity(value: &str) -> Option<f64> {
    let (end, numerator, denominator) = metric_quantity_scale(value.as_bytes());
    let multiplier = numerator as f64 / denominator as f64;
    value
        .get(..end)?
        .parse::<f64>()
        .ok()
        .map(|v| v * multiplier)
        .filter(|v| metric_positive_finite(v.to_bits()))
}
#[cfg(test)]
mod tests {
    #[test]
    fn limits_preserve_units_and_refuse_unknown_denominators() {
        for (input, number) in [
            ("1.5Ki", 1_536.),
            ("1.5Mi", 1_572_864.),
            ("8Gi", 8_589_934_592.),
            ("2Ti", 2_199_023_255_552.),
            ("2000m", 2.),
            ("2k", 2_000.),
            ("2M", 2_000_000.),
            ("2G", 2_000_000_000.),
            ("2e3", 2_000.),
            ("2e3Ki", 2_048_000.),
            ("+1.5", 1.5),
        ] {
            assert_eq!(super::quantity(input), Some(number), "{input}");
        }
        for input in [
            "", "m", "0", "-2", "NaN", "unknown", "2mi", "2Pi", "234µ", "2éKi", "1e308Ti",
        ] {
            assert_eq!(super::quantity(input), None, "{input}");
        }
    }
}
