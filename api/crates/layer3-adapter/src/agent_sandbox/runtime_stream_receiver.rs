//! Receiver replacement and absence verification for suspended or retired Sandboxes.
use crate::agent_sandbox::pool::cleanup_inventory;
use kube::ResourceExt;

use super::super::{
    api_error, model, parse_handle, rejected, unavailable, AgentSandboxClient, PodBinding,
};
use crate::{Result, RuntimeHandle};

impl AgentSandboxClient {
    // formal: blocked — Snapshot all Pods in the member namespace with no label selector. | Kubernetes resource snapshots | agent_sandbox::paused_receiver_tests::retained_member_inventory_keeps_alternate_names_and_the_captured_uid
    pub(crate) async fn member_pod_uids(
        &self,
        member_uid: &str,
        captured_uid: Option<&str>,
    ) -> Result<Vec<String>> {
        let pods = cleanup_inventory::complete(&self.pods).await?;
        let mut owned = Vec::new();
        for pod in pods {
            if pod.namespace().as_deref() != Some(self.config.namespace.as_str()) {
                return Err(rejected("Pod observation belongs to another namespace"));
            }
            if captured_uid.is_some_and(|uid| pod.metadata.uid.as_deref() == Some(uid))
                || pod
                    .metadata
                    .owner_references
                    .iter()
                    .flatten()
                    .any(|owner| owner.uid == member_uid)
            {
                owned.push(
                    pod.uid()
                        .filter(|uid| !uid.is_empty())
                        .ok_or_else(|| rejected("owned Pod has no UID"))?,
                );
            }
        }
        Ok(owned)
    }

    // formal: blocked — Confirm the exact member, Home and suspended provider revision. | Kubernetes native Home graph | retained_receiver::replacement_requires_a_single_owned_pod
    pub(crate) async fn verify_stopped_predecessor_member(
        &self,
        runtime: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
    ) -> Result<()> {
        let origin = self.native_runtime_home_origin(runtime, home)?;
        let member = self.pools.prove_native_home(home).await?;
        if origin.sandbox_uid != stopped.uid
            || home.identity()? != stopped.home_identity
            || member.resource_version().as_deref() != Some(stopped.resource_version.as_str())
            || stopped.resource_version.is_empty()
            || member
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str())
                != Some("Suspended")
        {
            return Err(unavailable("Suspended predecessor authority changed"));
        }
        Ok(())
    }

    pub(crate) async fn observe_replacement_receiver(
        &self,
        runtime: &RuntimeHandle,
        predecessor: &PodBinding,
        sandbox_id: &str,
        generation: u64,
    ) -> Result<PodBinding> {
        let unresolved = || unavailable("Replacement predecessor receiver absence is unconfirmed");
        let (name, uid) = parse_handle(runtime)?;
        if name != predecessor.sandbox_name
            || uid != predecessor.sandbox_uid
            || predecessor.pod_uid.is_empty()
            || predecessor
                .runtime_generation
                .is_none_or(|source| source == 0 || source >= generation)
        {
            return Err(rejected(
                "Replacement predecessor differs from the captured receiver",
            ));
        }
        let member = self.get(runtime).await?.ok_or_else(unresolved)?;
        if member.name_any() != name
            || member.metadata.deletion_timestamp.is_some()
            || !model::ready(&member)
            || member.annotations().get("cma/sandbox").map(String::as_str) != Some(sandbox_id)
            || member.annotations().get("cma/runtime-generation") != Some(&generation.to_string())
            || member
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str())
                != Some("Running")
        {
            return Err(unresolved());
        }
        let pod = self
            .pools
            .member_successor_pod(name, uid, &predecessor.pod_uid)
            .await?;
        if !model::owned_pod(&pod, &self.config, name, uid)
            || (predecessor.pod_name != name
                && self
                    .pools
                    .pod_absence_version(&predecessor.pod_name, uid, Some(&predecessor.pod_uid))
                    .await?
                    .is_none())
        {
            return Err(unresolved());
        }
        let binding = model::runtime_pod_binding(&member, &pod)?;
        let after = self.get(runtime).await?.ok_or_else(unresolved)?;
        if after != member {
            return Err(unresolved());
        }
        Ok(binding)
    }

    pub(crate) async fn verify_paused_receiver_absent(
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
            || expected
                .runtime_generation
                .is_none_or(|captured| captured == 0 || captured > generation)
        {
            return Err(rejected("Pause binding differs from the captured receiver"));
        }
        let absent = || unavailable("Suspended Sandbox receiver absence is unconfirmed");
        let before = self.get(runtime).await?.ok_or_else(absent)?;
        let generation = generation.to_string();
        if before.name_any() != name
            || before.metadata.deletion_timestamp.is_some()
            || before
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str())
                != Some("Suspended")
            || before.annotations().get("cma/sandbox").map(String::as_str) != Some(sandbox_id)
            || before.annotations().get("cma/runtime-generation") != Some(&generation)
        {
            return Err(absent());
        }
        if self
            .pools
            .pod_absence_version(name, uid, Some(&expected.pod_uid))
            .await?
            .is_none()
            || (expected.pod_name != name
                && self
                    .pools
                    .pod_absence_version(&expected.pod_name, uid, Some(&expected.pod_uid))
                    .await?
                    .is_none())
        {
            return Err(absent());
        }
        let after = self.get(runtime).await?.ok_or_else(absent)?;
        if before.resource_version() != after.resource_version() || before != after {
            return Err(absent());
        }
        Ok(())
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
