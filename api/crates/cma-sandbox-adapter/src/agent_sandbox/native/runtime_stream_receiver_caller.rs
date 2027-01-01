//! Original Layer 3 receiver provider operations and errors.
use kube::ResourceExt;
use crate::retirement_policy::retirement_identity_field_matches;
use crate::runtime_stream_receiver::{self as receiver, ReceiverSubject};
use crate::runtime_stream_receiver_policy::{
    retired_member_state, retired_pod_absence, retired_receiver_identity, retired_second_read_needed,
};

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

    // formal: blocked — Qualify the captured receiver and prove absence at the original Pod names. | Kubernetes named reads and owned metadata | Preserve the exact retirement identity, member UID, deletion gate and both named absence witnesses. | agent_sandbox::native::http_tests::paused_receiver_tests::retired_receiver_requires_the_original_identity_and_both_named_reads
    pub(crate) async fn verify_retired_receiver_absent(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        if !retired_receiver_identity(
            name,
            uid,
            &expected.sandbox_name,
            &expected.sandbox_uid,
            &expected.pod_uid,
            generation,
            expected.runtime_generation,
        ) {
            return Err(rejected(
                "Retirement binding differs from the captured receiver",
            ));
        }
        let absent = || unavailable("Retired Sandbox receiver absence is unconfirmed");
        if let Some(obj) = self.sandboxes.get_opt(name).await.map_err(api_error)? {
            if retirement_identity_field_matches(obj.uid().as_deref(), uid) {
                self.owned(&obj)?;
                if !retired_member_state(
                    &obj.name_any(),
                    name,
                    obj.metadata.deletion_timestamp.is_some(),
                    obj.annotations().get("cma/sandbox").map(String::as_str),
                    sandbox_id,
                ) {
                    return Err(absent());
                }
            }
        }
        let first = self
            .pools
            .pod_absence_version(name, uid, Some(&expected.pod_uid))
            .await?;
        let second = if retired_second_read_needed(name, &expected.pod_name, first.as_deref()) {
            self.pools
                .pod_absence_version(&expected.pod_name, uid, Some(&expected.pod_uid))
                .await?
        } else {
            None
        };
        if !retired_pod_absence(name, &expected.pod_name, first.as_deref(), second.as_deref()) {
            return Err(absent());
        }
        Ok(())
    }
}
