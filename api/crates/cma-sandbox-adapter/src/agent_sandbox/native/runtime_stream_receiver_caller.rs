//! Original Layer 3 receiver provider operations and errors.
use kube::ResourceExt;
use crate::runtime_stream_receiver::{self as receiver, ReceiverSubject};

use super::super::{
    api_error, model, parse_handle, rejected, unavailable, AgentSandboxClient, PodBinding,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::Result;

impl AgentSandboxClient {
    // formal: core — Resolve the retained handle and supply the original named provider reads. | cma_sandbox_adapter::runtime_stream_receiver::observe_replacement_receiver
    pub(crate) async fn observe_replacement_receiver(
        &self,
        runtime: &RuntimeHandle,
        predecessor: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<PodBinding> {
        let (name, uid) = parse_handle(runtime)?;
        receiver::observe_replacement_receiver(
            ReceiverSubject {
                name,
                uid,
                sandbox_id,
                generation,
                captured: predecessor,
            },
            || self.get(runtime),
            || {
                self.pools
                    .member_successor_pod(name, uid, &predecessor.pod_uid)
            },
            || {
                self.pools.pod_absence_version(
                    &predecessor.pod_name,
                    uid,
                    Some(&predecessor.pod_uid),
                )
            },
            model::ready,
            |pod| model::owned_pod(pod, &self.config, name, uid),
            model::runtime_pod_binding,
            rejected,
            unavailable,
        )
        .await
    }

    // formal: core — Resolve the retained handle and supply the original named member and Pod reads. | cma_sandbox_adapter::runtime_stream_receiver::verify_paused_receiver_absent
    pub(crate) async fn verify_paused_receiver_absent(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        receiver::verify_paused_receiver_absent(
            ReceiverSubject {
                name,
                uid,
                sandbox_id,
                generation,
                captured: expected,
            },
            || self.get(runtime),
            |pod_name| {
                self.pools
                    .pod_absence_version(pod_name, uid, Some(&expected.pod_uid))
            },
            rejected,
            unavailable,
        )
        .await
    }

    pub(crate) async fn verify_retired_receiver_absent(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        if name != expected.sandbox_name
            || uid != expected.sandbox_uid
            || expected.pod_uid.is_empty()
            || generation == 0
            || expected.runtime_generation != Some(generation)
        {
            return Err(rejected(
                "Retirement binding differs from the captured receiver",
            ));
        }
        let absent = || unavailable("Retired Sandbox receiver absence is unconfirmed");
        if let Some(obj) = self.sandboxes.get_opt(name).await.map_err(api_error)? {
            if obj.uid().as_deref() == Some(uid) {
                self.owned(&obj)?;
                if obj.name_any() != name
                    || obj.metadata.deletion_timestamp.is_none()
                    || obj.annotations().get("cma/sandbox").map(String::as_str) != Some(sandbox_id)
                {
                    return Err(absent());
                }
            }
        }
        let pod_gone = self
            .pools
            .pod_absence_version(name, uid, Some(&expected.pod_uid))
            .await?
            .is_some()
            && (expected.pod_name == name
                || self
                    .pools
                    .pod_absence_version(&expected.pod_name, uid, Some(&expected.pod_uid))
                    .await?
                    .is_some());
        if !pod_gone {
            return Err(absent());
        }
        Ok(())
    }
}
