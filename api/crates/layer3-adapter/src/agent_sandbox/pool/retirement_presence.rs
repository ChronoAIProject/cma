use kube::ResourceExt;

use super::{api_error, association::owners, AgentSandboxPools, NativePoolHomeOrigin, Result};

impl AgentSandboxPools {
    pub(super) async fn retirement_presence(
        &self,
        origin: &NativePoolHomeOrigin,
    ) -> Result<(bool, bool)> {
        let Some(member) = &origin.claim.sandbox_name else {
            return Ok((false, false));
        };
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &origin.claim.request.home,
        )?;
        let volume_name = format!("home-{member}");
        let (pod, volume) = tokio::try_join!(
            self.pods.get_opt(member),
            self.volumes.get_opt(&volume_name),
        )
        .map_err(api_error)?;
        let runtime = pod.as_ref().is_some_and(|pod| {
            pod.namespace().as_deref() == Some(&self.config.namespace)
                && pod.uid().is_some_and(|uid| !uid.is_empty())
                && pod.metadata.deletion_timestamp.is_none()
                && pod
                    .data
                    .pointer("/status/phase")
                    .and_then(serde_json::Value::as_str)
                    == Some("Running")
                && matches!(owners(pod), [owner] if owner.controller == Some(true)
                    && owner.kind == "Sandbox" && owner.api_version == super::API_VERSION
                    && owner.name == *member && owner.uid == origin.sandbox_uid)
        });
        let disk = match volume {
            Some(volume) if volume.uid().as_deref() == Some(&origin.pvc_uid) => {
                if volume.metadata.deletion_timestamp.is_some() {
                    false
                } else {
                    self.validate_native_volume(&volume, origin)?;
                    true
                }
            }
            _ => false,
        };
        Ok((runtime, disk))
    }
}
