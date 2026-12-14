use super::{
    api_error, unavailable, v2_cleanup::foreground_delete_params, AgentSandboxPools,
    NativePoolMember, Result,
};
use kube::ResourceExt;

const RETIRE_GRACE_SECONDS: u32 = 15;

impl AgentSandboxPools {
    pub(super) async fn stop_retiring_pod(&self, member: &NativePoolMember) -> Result<()> {
        let Some(pod) = self.pods.get_opt(&member.name).await.map_err(api_error)? else {
            return Ok(());
        };
        if pod.namespace().as_deref() != Some(&self.config.namespace)
            || pod.name_any() != member.name
            || !pod.owner_references().iter().any(|owner| {
                owner.controller == Some(true)
                    && owner.api_version == "agents.x-k8s.io/v1beta1"
                    && owner.kind == "Sandbox"
                    && owner.name == member.name
                    && owner.uid == member.uid
            })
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
