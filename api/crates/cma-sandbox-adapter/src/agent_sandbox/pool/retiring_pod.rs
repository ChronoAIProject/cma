use super::{
    api_error, unavailable, v2_cleanup::foreground_delete_params, AgentSandboxPools,
    NativePoolMember, Result,
};
use kube::ResourceExt;

const RETIRE_GRACE_SECONDS: u32 = 15;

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
        .is_some_and(|grace| grace > u64::from(RETIRE_GRACE_SECONDS))
}

impl AgentSandboxPools {
    pub(super) async fn stop_retiring_pod(&self, member: &NativePoolMember) -> Result<()> {
        let pod = match self.pods.get_opt(&member.name).await {
            Ok(Some(pod)) => pod,
            Ok(None) => return Ok(()),
            Err(kube::Error::Api(error)) if error.code == 403 => return Ok(()),
            Err(error) => return Err(api_error(error)),
        };
        if pod.namespace().as_deref() != Some(&self.config.namespace)
            || pod.name_any() != member.name
            || !matches!(pod.owner_references(), [owner]
                if owner.controller == Some(true)
                    && owner.api_version == "agents.x-k8s.io/v1beta1"
                    && owner.kind == "Sandbox"
                    && owner.name == member.name
                    && owner.uid == member.uid)
            || !can_shorten(&pod.data["spec"])
        {
            return Ok(());
        }
        if let Some(deadline) = &pod.metadata.deletion_timestamp {
            // A replay can only bring a terminating Pod's stop deadline forward.
            let remaining =
                deadline.0.as_second() - time::OffsetDateTime::now_utc().unix_timestamp();
            if remaining <= i64::from(RETIRE_GRACE_SECONDS)
                || pod
                    .metadata
                    .deletion_grace_period_seconds
                    .is_none_or(|grace| grace <= i64::from(RETIRE_GRACE_SECONDS))
            {
                return Ok(());
            }
        }
        let mut params = foreground_delete_params(&pod)?;
        params.grace_period_seconds = Some(RETIRE_GRACE_SECONDS);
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
