use super::*;
use crate::{HomePreparation, HomeProvisionReceipt};

const DISPATCH_LABEL: &str = "cma/provider-home-dispatch";

impl PersistentHomeVolumes {
    pub(super) fn recovered_claim(
        &self,
        request: &HomeVolumeRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<HomeVolumeReceipt> {
        if claim.metadata.deletion_timestamp.is_some() {
            return Err(AdapterError::Unavailable(
                "durable home is being released".into(),
            ));
        }
        self.receipt(request, claim)
    }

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
        if let Some(claim) = self.read(request).await? {
            if require_ack {
                return Err(AdapterError::Unavailable(
                    "existing home cannot acquire original creation acknowledgement".into(),
                ));
            }
            return Ok(HomePreparation::Existing(
                self.recovered_claim(request, &claim)?,
            ));
        }
        let mut desired = identity::desired_claim(&self.namespace, &self.controller, request)?;
        if let Some(marker) = &marker {
            desired
                .metadata
                .labels
                .get_or_insert_default()
                .insert(DISPATCH_LABEL.into(), marker.clone());
        }
        let original_post = operation
            .map(|_| crate::agent_sandbox::single_create_request(&self.claims, &desired))
            .transpose()?;
        Ok(HomePreparation::Create(Box::pin(async move {
            let response = match original_post {
                Some(request) => self.client.request(request).await,
                None => self.claims.create(&PostParams::default(), &desired).await,
            };
            let claim = match response {
                Ok(claim) => claim,
                Err(error) => {
                    if !require_ack {
                        if let Some(claim) = self.read(request).await? {
                            return Ok((self.recovered_claim(request, &claim)?, None));
                        }
                    }
                    return Err(failure("allocate durable home", error));
                }
            };
            let receipt = self.receipt(request, &claim)?;
            if claim.metadata.deletion_timestamp.is_some() {
                return Err(invalid());
            }
            let Some(operation_id) = operation else {
                return Ok((receipt, None));
            };
            if claim
                .metadata
                .labels
                .as_ref()
                .and_then(|labels| labels.get(DISPATCH_LABEL))
                != marker.as_ref()
            {
                return Err(invalid());
            }
            let result = HomeProvisionReceipt {
                provider_scope: self.scope.clone(),
                home: HomeVolumeAttachment {
                    request: request.clone(),
                    receipt: receipt.clone(),
                },
                operation_id: operation_id.to_owned(),
                creation_resource_version: claim
                    .metadata
                    .resource_version
                    .clone()
                    .ok_or_else(invalid)?,
                creation_response_sha256: crate::provider_request_digest(&claim)?,
            };
            result.validate()?;
            Ok((receipt, Some(result)))
        })))
    }
}
fn invalid() -> AdapterError {
    AdapterError::Rejected("original home creation response is invalid".into())
}
#[cfg(test)]
#[path = "home_original_claim_tests.rs"]
mod tests;
