//! Receiver replacement and absence verification for suspended or retired Sandboxes.
use kube::ResourceExt;

use super::super::{
    api_error, model, parse_handle, rejected, unavailable, AgentSandboxClient, PodBinding,
};
use crate::{Result, RuntimeHandle};

impl AgentSandboxClient {
    // formal: blocked — Forward the member and captured Pod UID to the inventory reader. | agent_sandbox::paused_receiver_tests::retained_member_inventory_keeps_alternate_names_and_the_captured_uid
    pub(crate) async fn member_pod_uids(
        &self,
        member_uid: &str,
        captured_uid: Option<&str>,
    ) -> Result<Vec<String>> {
        self.pools.member_pod_uids(member_uid, captured_uid).await
    }

    // formal: blocked — Confirm the exact member, Home and suspended provider revision. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    pub(crate) async fn verify_stopped_predecessor_member(
        &self,
        runtime: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
    ) -> Result<()> {
        self.native_runtime_home_origin(runtime, home)?;
        let member = self.pools.prove_native_home(home).await?;
        if !crate::provider::retained_receiver_rules::suspended_predecessor_member(
            &stopped.uid,
            &stopped.home_identity,
            &stopped.resource_version,
            member.metadata.uid.as_deref(),
            &home.identity()?,
            member.metadata.resource_version.as_deref(),
            member
                .data
                .pointer("/spec/operatingMode")
                .and_then(|mode| mode.as_str()),
        ) {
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
