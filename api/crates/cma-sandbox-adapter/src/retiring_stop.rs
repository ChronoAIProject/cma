use super::{
    api_error, unavailable, v2_cleanup::foreground_delete_params, AgentSandboxPools,
    NativePoolMember, Result,
};
use cma_sandbox_adapter::{
    retiring_pod_matches, retiring_stop_advances, RetiringPodOwner, RETIRING_POD_GRACE_SECONDS,
};
use kube::ResourceExt;

// Only the standard runtime running as PID 1 has the bounded TERM drain.
// Leave custom shutdown hooks, sidecars and shorter policies alone.
fn can_shorten(spec: &serde_json::Value) -> bool {
    let Some([runtime]) = spec["containers"].as_array().map(Vec::as_slice) else {
        return false;
    };
    if runtime["name"] != "runtime"
        || runtime.pointer("/command/0").and_then(|v| v.as_str())
            != Some(crate::DEFAULT_SUPERVISOR_PROGRAM)
        || !runtime["lifecycle"].is_null()
        || spec["shareProcessNamespace"] == true
        || spec["hostPID"] == true
        || spec["initContainers"].as_array().is_some_and(|containers| {
            containers
                .iter()
                .any(|c| c["restartPolicy"] == "Always" || !c["lifecycle"].is_null())
        })
    {
        return false;
    }
    spec["terminationGracePeriodSeconds"]
        .as_u64()
        .is_some_and(|grace| grace > u64::from(RETIRING_POD_GRACE_SECONDS))
}

impl AgentSandboxPools {
    pub(super) async fn stop_retiring_pod(&self, member: &NativePoolMember) -> Result<()> {
        let pod = match self.pods.get_opt(&member.name).await {
            Ok(Some(pod)) => pod,
            Ok(None) => return Ok(()),
            Err(kube::Error::Api(error)) if error.code == 403 => return Ok(()),
            Err(error) => return Err(api_error(error)),
        };
        let owner = match pod.owner_references() {
            [owner] => Some(RetiringPodOwner {
                controller: owner.controller,
                api_version: &owner.api_version,
                kind: &owner.kind,
                name: &owner.name,
                uid: &owner.uid,
            }),
            _ => None,
        };
        if !retiring_pod_matches(
            pod.namespace().as_deref(),
            &pod.name_any(),
            owner,
            &self.config.namespace,
            &member.name,
            &member.uid,
        ) || !can_shorten(&pod.data["spec"])
        {
            return Ok(());
        }
        if let Some(deadline) = &pod.metadata.deletion_timestamp {
            // A replay can only bring a terminating Pod's stop deadline forward.
            if !retiring_stop_advances(
                deadline.0.as_second(),
                time::OffsetDateTime::now_utc().unix_timestamp(),
                pod.metadata.deletion_grace_period_seconds,
            ) {
                return Ok(());
            }
        }
        let mut params = foreground_delete_params(&pod)?;
        params.grace_period_seconds = Some(RETIRING_POD_GRACE_SECONDS);
        match self.pods.delete(&member.name, &params).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(error)) if matches!(error.code, 403 | 404) => Ok(()),
            Err(kube::Error::Api(error)) if matches!(error.code, 409 | 412) => {
                Err(unavailable("retiring Pod changed before deletion"))
            }
            Err(error) => Err(api_error(error)),
        }
    }
}
