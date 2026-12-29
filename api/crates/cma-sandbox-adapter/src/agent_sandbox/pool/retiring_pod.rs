use super::{
    api_error, unavailable, v2_cleanup::delete_fence_error, AgentSandboxPools, NativePoolMember,
    Result,
};
use cma_sandbox_adapter::retiring_pod_delete_params;

impl AgentSandboxPools {
    pub(super) async fn stop_retiring_pod(&self, member: &NativePoolMember) -> Result<()> {
        let pod = match self.pods.get_opt(&member.name).await {
            Ok(Some(pod)) => pod,
            Ok(None) => return Ok(()),
            Err(kube::Error::Api(error)) if error.code == 403 => return Ok(()),
            Err(error) => return Err(api_error(error)),
        };
        let Some(params) = retiring_pod_delete_params(
            &pod,
            &self.config.namespace,
            &member.name,
            &member.uid,
            crate::DEFAULT_SUPERVISOR_PROGRAM,
            || time::OffsetDateTime::now_utc().unix_timestamp(),
        )
        .map_err(delete_fence_error)?
        else {
            return Ok(());
        };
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
