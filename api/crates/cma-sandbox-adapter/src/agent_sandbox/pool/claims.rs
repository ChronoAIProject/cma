use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    ResourceExt,
};

use crate::native_ownership::claim_receipt::{
    claim_receipt_assignment_matches, claim_receipt_uid_matches,
};

use super::create_rollback::ClaimRollbackGuard;

use super::{
    api_error, create_observed, model, rejected, unavailable, AgentSandboxPools, NativePoolClaim,
    NativePoolClaimRequest, Result,
};

impl AgentSandboxPools {
    pub(crate) async fn wait_claim_absent(&self, original: &NativePoolClaim) -> Result<()> {
        tokio::time::timeout(std::time::Duration::from_secs(120), async {
            loop {
                let Some(claim) = self
                    .claims
                    .get_opt(&original.name)
                    .await
                    .map_err(api_error)?
                else {
                    return Ok(());
                };
                if !claim_receipt_uid_matches(claim.uid().as_deref(), &original.uid) {
                    return Err(rejected("native claim UID changed during retirement"));
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        })
        .await
        .map_err(|_| unavailable("native claim retirement is still pending"))?
    }

    /// Only call after storing the request. Name derives from logical Sandbox and
    /// generation, so a changed image/pool cannot allocate a second claim on retry.
    pub async fn claim(&self, request: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        self.claim_inner(request, None).await
    }

    pub(super) async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> Result<NativePoolClaim> {
        self.claim_inner(request, Some(allocation_key)).await
    }

    async fn claim_inner(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: Option<&str>,
    ) -> Result<NativePoolClaim> {
        let sandbox_id = &request.home.sandbox_id;
        let sandbox_id = match allocation_key {
            Some(key) => super::super::model::allocation_sandbox_id(key, sandbox_id)?,
            None => sandbox_id,
        };
        let desired = model::claim_named(&self.config, request, sandbox_id)?;
        let name = desired.name_any();
        // Speculate only for native homes. Replay must not wait for policy:
        // dropping its pending read is safe because neither branch can write.
        let observed = self.claims.get_opt(&name);
        let binding = self.verify_binding(&request.pool);
        tokio::pin!(observed, binding);
        let (observed, policy) = if request.home.policy.is_native_vct() {
            tokio::select! {
                observed = &mut observed => (observed, None),
                policy = &mut binding => (observed.await, Some(policy)),
            }
        } else {
            (observed.await, None)
        };
        use super::super::allocation_dispatch;
        use crate::create_allocation::{AllocationResource, ALLOCATION_DISPATCH};
        let journal = ALLOCATION_DISPATCH.try_with(std::sync::Arc::clone).ok();
        let post = if journal.is_some() {
            if allocation_key.is_none() {
                return Err(rejected("journaled Claim lacks an admitted allocation key"));
            }
            let scope = self
                .create_scope
                .as_ref()
                .ok_or_else(|| rejected("journaled Claim lacks its compute provider scope"))?;
            allocation_dispatch::recorded_post(
                &request.home.sandbox_id,
                request.runtime_generation,
                scope,
                AllocationResource::Claim,
                &desired,
            )?
        } else {
            None
        };
        let actual = match observed.map_err(api_error)? {
            Some(actual) => {
                if let Some((post, journal)) = post.as_ref().zip(journal.as_ref()) {
                    verify_claim(&actual, &desired)?;
                    let object = allocation_dispatch::observe(post, &actual)?;
                    journal.journal.observe_post(post, &object).await?;
                }
                actual
            }
            None => {
                request.pool.spec.validate()?;
                if let Some(policy) = policy {
                    policy?;
                } else {
                    binding.await?;
                }
                if let Some(post) = post {
                    // Send the numbered Create POST only once per journal record.
                    allocation_dispatch::create(
                        &self.claims,
                        &desired,
                        post,
                        async |desired| allocation_dispatch::send_once(&self.claims, desired).await,
                        verify_claim,
                    )
                    .await?
                } else {
                    create_observed(&self.claims, &desired).await?
                }
            }
        };
        verify_claim(&actual, &desired)?;
        receipt(request, &actual)
    }

    /// A persisted claim receipt never silently acquires a replacement claim UID.
    pub async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim> {
        self.observe_claim_resource(original)
            .await
            .map(|(current, _)| current)
    }

    pub(super) async fn observe_claim_resource(
        &self,
        original: &NativePoolClaim,
    ) -> Result<(NativePoolClaim, DynamicObject)> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        if original.name != desired.name_any() || !super::super::model::dns_label(&original.uid) {
            return Err(rejected("native claim receipt is invalid"));
        }
        let actual = self
            .claims
            .get_opt(&original.name)
            .await
            .map_err(api_error)?
            .ok_or_else(|| unavailable("native claim no longer exists"))?;
        verify_claim(&actual, &desired)?;
        if !claim_receipt_uid_matches(actual.uid().as_deref(), &original.uid) {
            return Err(rejected("native claim UID changed"));
        }
        let current = receipt(&original.request, &actual)?;
        if !claim_receipt_assignment_matches(
            current.sandbox_name.as_deref(),
            original.sandbox_name.as_deref(),
        ) {
            return Err(rejected("native claim changed its assigned Sandbox"));
        }
        Ok((current, actual))
    }

    /// Request foreground deletion, then let the lifecycle worker establish both
    /// claim and original owned Pod absence before releasing the adopted home.
    /// A missing claim alone is deliberately not returned as a finality receipt.
    pub async fn delete_claim(&self, original: &NativePoolClaim) -> Result<()> {
        self.delete_claim_after_confirmation(original, None).await
    }

    pub(super) async fn delete_claim_after_confirmation(
        &self,
        original: &NativePoolClaim,
        guard: Option<&ClaimRollbackGuard<'_>>,
    ) -> Result<()> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        if original.name != desired.name_any() || !super::super::model::dns_label(&original.uid) {
            return Err(rejected("native claim receipt is invalid"));
        }
        let Some(actual) = self
            .claims
            .get_opt(&original.name)
            .await
            .map_err(api_error)?
        else {
            return Ok(());
        };
        if !claim_receipt_uid_matches(actual.uid().as_deref(), &original.uid) {
            return Err(rejected("native claim UID changed before deletion"));
        }
        let mut observed = actual.clone();
        observed.metadata.deletion_timestamp = None;
        verify_claim(&observed, &desired)?;
        if let Some(assigned) = original.sandbox_name.as_deref() {
            let observed = receipt(&original.request, &observed)?;
            if !claim_receipt_assignment_matches(observed.sandbox_name.as_deref(), Some(assigned)) {
                return Err(rejected(
                    "native claim changed its assigned Sandbox before deletion",
                ));
            }
        }
        if actual.metadata.deletion_timestamp.is_some() {
            return Ok(());
        }
        let params = DeleteParams {
            propagation_policy: Some(PropagationPolicy::Foreground),
            preconditions: Some(Preconditions {
                uid: actual.uid(),
                resource_version: actual.resource_version(),
            }),
            ..Default::default()
        };
        if let Some(guard) = guard {
            guard.confirm().await?;
        }
        match self.claims.delete(&original.name, &params).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(error)) if error.code == 404 => Ok(()),
            Err(error) => Err(api_error(error)),
        }
    }
}

pub(super) fn verify_claim(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    model::verify(actual, desired)?;
    // A claim with overrides or expiry no longer has the admitted warm semantics.
    if ["env", "volumeClaimTemplates"].into_iter().any(|key| {
        actual.data["spec"]
            .get(key)
            .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
    }) || ["lifecycle", "additionalPodMetadata"]
        .into_iter()
        .any(|key| {
            actual.data["spec"]
                .get(key)
                .is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()))
        })
    {
        return Err(rejected("native claim contains unadmitted overrides"));
    }
    Ok(())
}

pub(super) fn receipt(
    request: &NativePoolClaimRequest,
    actual: &DynamicObject,
) -> Result<NativePoolClaim> {
    let assigned = actual
        .data
        .pointer("/status/sandbox/name")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty());
    if assigned.is_some_and(|name| !super::super::model::dns_label(name)) {
        return Err(rejected("native claim reports an invalid Sandbox name"));
    }
    Ok(NativePoolClaim {
        request: request.clone(),
        name: actual.name_any(),
        uid: actual
            .uid()
            .ok_or_else(|| rejected("native claim UID missing"))?,
        resource_version: actual
            .resource_version()
            .ok_or_else(|| rejected("native claim version missing"))?,
        sandbox_name: assigned.map(str::to_owned),
    })
}
