//! Retained request and receipt for an exact profile transfer.
use super::error::BindingError;
use super::transfer_identity::{
    profile_transfer_authorized, transfer_receipt_matches_source, valid_transfer_request,
};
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
    // formal: core — Apply the retained transfer authority and conceal mismatches. | binding::transfer_identity::profile_transfer_authorized
    pub fn authorize(
        &self,
        source: &ProviderBinding,
        destination: &ProviderBinding,
    ) -> Result<(), BindingError> {
        if !profile_transfer_authorized(self, source, destination) {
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
