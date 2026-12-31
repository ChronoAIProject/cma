//! Retained request and receipt for an exact profile transfer.
use super::error::BindingError;
use super::transfer_identity::{transfer_receipt_matches_source, valid_transfer_request};
use super::{BindingConversation, ProviderBinding};

pub use super::transfer_identity::{ProfileTransferReceipt, ProfileTransferRequest};

impl ProfileTransferRequest {
    // formal: core — Apply the exact transfer request validation and map its refusal. | binding::transfer_identity::valid_transfer_request
    pub fn validate(&self) -> Result<(), BindingError> {
        if !valid_transfer_request(self) {
            return Err(BindingError::InvalidRequest(
                "invalid profile transfer".into(),
            ));
        }
        Ok(())
    }
    // formal: open — Prove equal manager and owner authority across both retained bindings.
    pub fn authorize(
        &self,
        source: &ProviderBinding,
        destination: &ProviderBinding,
    ) -> Result<(), BindingError> {
        if source.binding_id != self.source_binding_id
            || destination.binding_id != self.destination_binding_id
            || source.manager != self.manager
            || destination.manager != self.manager
            || source.resource_owner() != self.owner
            || destination.resource_owner() != self.owner
        {
            return Err(BindingError::NotFound);
        }
        Ok(())
    }
}

impl ProfileTransferReceipt {
    // formal: core — Validate the request first, then apply the exact retired source comparison. | binding::transfer_identity::transfer_receipt_matches_source
    pub fn validate_source(&self, source: &BindingConversation) -> Result<(), String> {
        self.request.validate().map_err(|error| error.to_string())?;
        if !transfer_receipt_matches_source(self, source) {
            return Err("profile transfer receipt disagrees with retired source".into());
        }
        Ok(())
    }
}
