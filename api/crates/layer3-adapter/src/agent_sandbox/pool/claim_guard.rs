//! Health checks precede home adoption; the original Claim always remains pinned.
use super::super::watch_read;
use super::{api_error, AgentSandboxPools, NativePoolClaim};
use crate::{agent_sandbox::claim_guard, Result};
use k8s_openapi::api::core::v1::Pod;
use kube::ResourceExt;

impl AgentSandboxPools {
    pub(super) async fn guard_claim_ready(&self, original: &NativePoolClaim) -> Result<()> {
        if !self.config.native_claim_guard_enabled || !original.request.home.policy.is_native_vct()
        {
            return Ok(());
        }
        claim_guard::wait_home(|| async {
            let current = self.observe_claim(original).await?;
            let name = current
                .sandbox_name
                .as_deref()
                .ok_or_else(|| super::unavailable("native claim has no assigned Sandbox"))?;
            let use_watch = self.has_reflector();
            let (member, pod) = tokio::join!(
                watch_read::get(&self.members, name, use_watch),
                watch_read::get_opt(&self.pods, name, use_watch)
            );
            let member = member.map_err(api_error)?;
            self.member_owned(&member, &current)?;
            let Some(value) = pod.map_err(api_error)? else {
                return Err(super::unavailable(
                    "native claim needs exactly one owned Pod",
                ));
            };
            let uid = member.uid().expect("member ownership validated UID");
            let pod: Pod = serde_json::from_value(
                serde_json::to_value(value).map_err(|_| super::rejected("invalid guarded Pod"))?,
            )
            .map_err(|_| super::rejected("invalid guarded Pod"))?;
            if !super::super::model::owned_pod(&pod, &self.config, name, &uid) {
                return Err(super::unavailable(
                    "native claim needs exactly one owned Pod",
                ));
            }
            claim_guard::sample(&member, &pod)
        })
        .await
        .map(|_| ())
    }
}
