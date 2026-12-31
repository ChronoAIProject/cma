//! Physical infrastructure diagnostics. These observations grant no owner access.
use super::{metric_observation::limits, metric_policy::*, model_pod_binding::PodBinding};
use futures_util::{stream, StreamExt};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, Api};
use kube::{api::ListParams, ResourceExt};
#[derive(Clone, Debug)]
pub struct MetricCandidate {
    pub namespace: String,
    pub deployment: String,
    pub native_uid: String,
    pub controller_uid: String,
    pub pod: PodBinding,
    pub pvc_name: String,
    pub pvc_uid: String,
    pub unassigned_pool: bool,
    pub cpu_limit: Option<f64>,
    pub memory_limit: Option<f64>,
}
pub struct MetricCandidates {
    pub items: Vec<MetricCandidate>,
    pub next: Option<String>,
    pub unproven: u64,
}
// formal: blocked — Observe one original provider page and count every incomplete candidate once. | Tokio timeout, Kube LIST and futures-util | Preserve the zero-LIST refusal, limit, opaque cursor, eight reads in flight and ten-second page bound. | native_metrics::metric_census_preserves_mixed_page_and_provider_failure
pub async fn metric_candidates<E>(
    pods: &Api<Pod>,
    zero_list: bool,
    selector: impl FnOnce() -> String,
    after: Option<&str>,
    qualify: impl Fn(Pod) -> futures_util::future::BoxFuture<'static, Result<MetricCandidate, E>>,
    api_error: impl FnOnce(kube::Error) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<MetricCandidates, E> {
    if !metric_list_allowed(zero_list) {
        return Err(unavailable(
            "Pod LIST metric diagnostics are disabled under Warm Pool v2 zero-LIST mode",
        ));
    }
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut params = ListParams::default().labels(&selector()).limit(100);
        if let Some(after) = after {
            params = params.continue_token(after);
        }
        let page = pods.list(&params).await.map_err(api_error)?;
        let mut result = MetricCandidates {
            items: Vec::new(),
            next: page.metadata.continue_.filter(|v| metric_nonempty(Some(v))),
            unproven: 0,
        };
        let futures: Vec<_> = page.items.into_iter().map(qualify).collect();
        let mut proofs = stream::iter(futures).buffer_unordered(8);
        while let Some(proof) = proofs.next().await {
            let (candidate, unproven) = metric_candidate_outcome(proof);
            result.items.extend(candidate);
            result.unproven += unproven;
        }
        Ok(result)
    })
    .await
    .map_err(|_| unavailable("metric candidate observation timed out"))?
}

// formal: blocked — Resolve each Pod through its actual Sandbox, controller and PVC. | kube GET, metadata, original controller and Pod binding callbacks | Use the exact single observed controller, namespace and UID, first Home volume, same live incarnation and actual limits. | native_metrics::metric_census_keeps_exact_owner_scope_and_limits
pub async fn metric_candidate<E>(
    pod: &Pod,
    namespace: &str,
    deployment: &str,
    members: &Api<DynamicObject>,
    claims: &Api<PersistentVolumeClaim>,
    owned: impl FnOnce(&Pod, &str, &str) -> bool,
    controller: impl AsyncFnOnce(&DynamicObject) -> Result<(bool, String), E>,
    bind: impl FnOnce(&DynamicObject, &Pod) -> Result<PodBinding, E>,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
) -> Result<MetricCandidate, E> {
    let refs = pod.metadata.owner_references.as_deref().unwrap_or_default();
    let owner = refs
        .first()
        .filter(|owner| {
            metric_sandbox_owner(
                refs.len(),
                &owner.kind,
                &owner.api_version,
                owner.controller,
            )
        })
        .ok_or_else(|| rejected("metric Pod native controller absent"))?;
    let member = members.get(&owner.name).await.map_err(&api_error)?;
    if !metric_exact_text(member.metadata.uid.as_deref(), &owner.uid)
        || !owned(pod, &owner.name, &owner.uid)
    {
        return Err(rejected("metric native Pod identity changed"));
    }
    let (unassigned_pool, controller_uid) = controller(&member).await?;
    let spec = pod
        .spec
        .as_ref()
        .ok_or_else(|| rejected("metric Pod spec absent"))?;
    if !metric_single_runtime(
        spec.containers.len(),
        spec.containers.first().map(|c| c.name.as_str()),
    ) {
        return Err(rejected("unsupported metric container"));
    }
    let pvc_name = spec
        .volumes
        .as_ref()
        .and_then(|vs| vs.iter().find(|v| metric_home_name(&v.name)))
        .and_then(|v| v.persistent_volume_claim.as_ref())
        .map(|v| v.claim_name.clone())
        .ok_or_else(|| rejected("metric home absent"))?;
    let volume = claims.get(&pvc_name).await.map_err(api_error)?;
    let refs = volume
        .metadata
        .owner_references
        .as_deref()
        .unwrap_or_default();
    if !refs.first().is_some_and(|pvc_owner| {
        metric_sandbox_owner(
            refs.len(),
            &pvc_owner.kind,
            &pvc_owner.api_version,
            pvc_owner.controller,
        ) && metric_pvc_scope(
            volume.metadata.namespace.as_deref(),
            namespace,
            &pvc_owner.uid,
            &owner.uid,
            &pvc_owner.name,
            &owner.name,
        )
    }) {
        return Err(rejected("metric PVC native controller absent"));
    }
    let pvc_uid = volume
        .uid()
        .filter(|v| metric_nonempty(Some(v)))
        .ok_or_else(|| rejected("metric PVC UID absent"))?;
    let binding = bind(&member, pod)?;
    if !metric_incarnation(
        binding.runtime_container_id.as_deref(),
        binding.runtime_restart_count,
    ) {
        return Err(rejected("metric container incarnation absent"));
    }
    let (cpu_limit, memory_limit) = limits(&spec.containers[0]);
    Ok(MetricCandidate {
        namespace: namespace.into(),
        deployment: deployment.into(),
        native_uid: owner.uid.clone(),
        controller_uid,
        pod: binding,
        pvc_name,
        pvc_uid,
        unassigned_pool,
        cpu_limit,
        memory_limit,
    })
}
