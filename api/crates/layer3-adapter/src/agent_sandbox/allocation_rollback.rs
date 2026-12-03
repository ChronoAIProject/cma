//! Recover a fenced Create's original controller and prove its Pods are gone.
use kube::{api::ListParams, ResourceExt};

use super::{
    allocation_dispatch, api_error, lifecycle::delete_parameters, model, rejected,
    AgentSandboxClient,
};
use crate::create_allocation::{
    AllocationResource, AllocationRollbackJournal, CreateAllocationFinality,
    CreateAllocationRollback, RecordedAllocationPost,
};
use crate::Result;

impl AgentSandboxClient {
    pub async fn finalize_create_allocation(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
    ) -> Result<Option<CreateAllocationFinality>> {
        if let Some(claim) = rollback.native_claim.as_deref() {
            return self
                .pools
                .finalize_create_claim(rollback, claim, journal, &self.native_home_scope)
                .await;
        }
        let Some(record) = journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?
        else {
            return Ok(None);
        };
        let post = &record.post;
        if post.resource != AllocationResource::Sandbox
            || post.scope != self.scope
            || post.namespace != self.config.namespace
            || post.allocation != rollback.allocation
            || !model::dns_label(&post.name)
        {
            return Err(rejected(
                "Create rollback belongs to another provider allocation",
            ));
        }
        if record.refused {
            return self
                .finalize_refused_create(rollback, journal, &record)
                .await;
        }
        let actual = self
            .sandboxes
            .get_opt(&post.name)
            .await
            .map_err(api_error)?;
        if let Some(actual) = actual {
            let object = allocation_dispatch::observe(post, &actual)?;
            self.owned(&actual)?;
            if !matches_controller(rollback, &record, &object.uid)
                || actual.annotations().get("cma/sandbox") != Some(&rollback.allocation.sandbox_id)
                || actual.annotations().get("cma/runtime-generation")
                    != Some(&rollback.allocation.runtime_generation.to_string())
            {
                return Err(rejected("Create rollback controller identity changed"));
            }
            // The first authenticated readback can settle a lost Create reply.
            // Save its UID before any effects so a lost Delete reply also replays.
            journal.observe_post(post, &object).await?;
            if !self
                .current_fenced_controller(rollback, journal, &record, &object.uid)
                .await?
            {
                return Ok(None);
            }
            if actual.metadata.deletion_timestamp.is_none() {
                match self
                    .sandboxes
                    .delete(&post.name, &delete_parameters(&actual))
                    .await
                {
                    Ok(_) => {}
                    Err(kube::Error::Api(error)) if error.code == 404 => {}
                    Err(error) => return Err(api_error(error)),
                }
            }
            // Observe absence in a fresh call even if the DELETE was acknowledged.
            return Ok(None);
        }
        let Some(controller) = record.object.as_ref() else {
            return Ok(None);
        };
        if !matches_controller(rollback, &record, &controller.uid) {
            return Err(rejected(
                "Create rollback controller differs from original runtime",
            ));
        }
        let Some(_) = self.absent_allocation_name(&post.name).await? else {
            return Ok(None);
        };
        let Some(pod_list_version) = self
            .pools
            .member_pod_absence_version(&controller.uid)
            .await?
            .filter(|version| version != "0")
        else {
            return Ok(None);
        };
        let Some(controller_list_version) = self.absent_allocation_name(&post.name).await? else {
            return Ok(None);
        };
        if !self
            .current_fenced_controller(rollback, journal, &record, &controller.uid)
            .await?
        {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: Some(controller.clone()),
            claim: None,
            claim_list_version: None,
            controller_list_version,
            pod_list_version,
        }))
    }

    async fn finalize_refused_create(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
        record: &RecordedAllocationPost,
    ) -> Result<Option<CreateAllocationFinality>> {
        if record.object.is_some() || rollback.original_runtime.is_some() {
            return Err(rejected("refused Create has an allocation identity"));
        }
        let name = &record.post.name;
        if self.absent_allocation_name(name).await?.is_none() {
            return Ok(None);
        }
        let (pods, pod_list_version) =
            super::pool::cleanup_inventory::complete_with_version(&self.pods).await?;
        let tracking = super::pods::name_hash(name);
        if pod_list_version == "0"
            || pods.iter().any(|pod| {
                pod.namespace().as_deref() != Some(self.config.namespace.as_str())
                    || pod.name_any() == *name
                    || pod.labels().get(super::pods::TRACKING_LABEL) == Some(&tracking)
                    || pod
                        .metadata
                        .owner_references
                        .iter()
                        .flatten()
                        .any(|owner| owner.kind == "Sandbox" && owner.name == *name)
            })
        {
            return Ok(None);
        }
        let Some(controller_list_version) = self.absent_allocation_name(name).await? else {
            return Ok(None);
        };
        if journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?
            .as_ref()
            != Some(record)
        {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: None,
            claim: None,
            claim_list_version: None,
            controller_list_version,
            pod_list_version,
        }))
    }

    async fn current_fenced_controller(
        &self,
        rollback: &CreateAllocationRollback,
        journal: &dyn AllocationRollbackJournal,
        original: &RecordedAllocationPost,
        uid: &str,
    ) -> Result<bool> {
        Ok(journal
            .fenced_post(rollback, AllocationResource::Sandbox)
            .await?
            .is_some_and(|next| {
                next.post == original.post && next.object.is_some_and(|object| object.uid == uid)
            }))
    }

    async fn absent_allocation_name(&self, name: &str) -> Result<Option<String>> {
        let rows = self
            .sandboxes
            .list(&ListParams::default().fields(&format!("metadata.name={name}")))
            .await
            .map_err(api_error)?;
        if !rows.items.is_empty()
            || rows
                .metadata
                .continue_
                .is_some_and(|token| !token.is_empty())
        {
            return Ok(None);
        }
        Ok(rows
            .metadata
            .resource_version
            .filter(|version| !version.is_empty() && version != "0"))
    }
}

fn matches_controller(
    rollback: &CreateAllocationRollback,
    record: &RecordedAllocationPost,
    uid: &str,
) -> bool {
    record
        .object
        .as_ref()
        .is_none_or(|object| object.uid == uid)
        && rollback.original_runtime.as_ref().is_none_or(|handle| {
            super::parse_handle(handle).is_ok_and(|(name, expected_uid)| {
                (name, expected_uid) == (record.post.name.as_str(), uid)
            })
        })
}

#[cfg(test)]
#[path = "allocation_rollback_tests.rs"]
mod tests;
