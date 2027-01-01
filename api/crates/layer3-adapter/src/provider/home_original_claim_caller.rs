use super::*;
use crate::{HomePreparation, HomeProvisionReceipt};
use cma_sandbox_adapter::home_creation_policy::{
    home_claim_route, home_receipt_route, home_recovered_claim_allowed, HomeClaimRoute,
    HomeReceiptRoute,
};
use cma_sandbox_adapter::home_original_claim::{
    post_home_claim, HomePostError, HomePostEvidence, DISPATCH_LABEL,
};

impl PersistentHomeVolumes {
    // formal: blocked — Require a live claim before verifying its typed receipt. | Kubernetes claim metadata and typed Home receipt | Send the observed deletion timestamp to home_recovered_claim_allowed before checking the receipt. | provider::home_volumes::original_claim::tests::original_home_refuses_incomplete_or_releasing_claim_evidence
    pub(super) fn recovered_claim(
        &self,
        request: &HomeVolumeRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<HomeVolumeReceipt> {
        if !home_recovered_claim_allowed(claim.metadata.deletion_timestamp.is_some()) {
            return Err(AdapterError::Unavailable(
                "durable home is being released".into(),
            ));
        }
        self.receipt(request, claim)
    }

    // formal: blocked — Prepare the original request and issue a receipt only from verified acknowledgement. | Kubernetes Create and original Home receipt | Use home_claim_route and home_receipt_route for the observed claim and original acknowledgement. | provider::home_volumes::original_claim::tests::original_home_creation_requires_actual_post_acknowledgement
    pub(super) async fn plan_claim<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: Option<&'a str>,
        require_ack: bool,
    ) -> Result<HomePreparation<'a>> {
        self.validate_request_scope(request)?;
        self.verify_template(&request.policy).await?;
        let marker = operation
            .map(crate::provider::dispatch_marker)
            .transpose()?;
        match home_claim_route(self.read(request).await?, require_ack) {
            HomeClaimRoute::AlreadyPresent => {
                return Err(AdapterError::Unavailable(
                    "existing home cannot acquire original creation acknowledgement".into(),
                ));
            }
            HomeClaimRoute::Recover(claim) => {
                return Ok(HomePreparation::Existing(
                    self.recovered_claim(request, &claim)?,
                ));
            }
            HomeClaimRoute::Create => {}
        }
        let mut desired = identity::desired_claim(self.provider.namespace(), self.provider.controller(), request)?;
        if let Some(marker) = &marker {
            desired
                .metadata
                .labels
                .get_or_insert_default()
                .insert(DISPATCH_LABEL.into(), marker.clone());
        }
        let original_post = operation
            .map(|_| crate::agent_sandbox::single_create_request(self.provider.claims(), &desired))
            .transpose()?;
        Ok(HomePreparation::Create(Box::pin(async move {
            let claim = match post_home_claim(
                self.provider.claims(),
                self.provider.client(),
                &desired,
                original_post,
                require_ack,
                self.read(request),
            )
            .await
            {
                Ok(HomePostEvidence::Acknowledged(claim)) => claim,
                Ok(HomePostEvidence::Recovered(claim)) => {
                    return Ok((self.recovered_claim(request, &claim)?, None));
                }
                Err(HomePostError::Post(error)) => {
                    return Err(failure("allocate durable home", error));
                }
                Err(HomePostError::Recovery(error)) => return Err(error),
            };
            let receipt = self.receipt(request, &claim)?;
            let observed_marker = claim
                .metadata
                .labels
                .as_ref()
                .and_then(|labels| labels.get(DISPATCH_LABEL))
                .map(String::as_str);
            let (operation_id, version) = match home_receipt_route(
                claim.metadata.deletion_timestamp.is_some(),
                operation,
                marker.as_deref(),
                observed_marker,
                claim.metadata.resource_version.as_deref(),
            ) {
                Some(HomeReceiptRoute::WithReceipt { operation, version }) => (operation, version),
                Some(HomeReceiptRoute::WithoutReceipt) => return Ok((receipt, None)),
                None => return Err(invalid()),
            };
            let result = HomeProvisionReceipt {
                provider_scope: self.provider.scope().clone(),
                home: HomeVolumeAttachment {
                    request: request.clone(),
                    receipt: receipt.clone(),
                },
                operation_id: operation_id.to_owned(),
                creation_resource_version: version.to_owned(),
                creation_response_sha256: crate::provider_request_digest(&claim)?,
            };
            result.validate()?;
            Ok((receipt, Some(result)))
        })))
    }
}
// formal: no decision — Construct the original receipt refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected("original home creation response is invalid".into())
}
#[cfg(test)]
#[path = "home_original_claim_tests.rs"]
mod tests;
