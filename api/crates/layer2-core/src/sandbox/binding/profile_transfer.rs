//! Transfer service for deleted profile partitions.
pub use super::transfer_records::{ProfileTransferReceipt, ProfileTransferRequest};
use super::{BindingError, BindingService};

impl BindingService {
    pub async fn transfer_profile_conversation(
        &self,
        caller: &crate::Caller,
        mut request: ProfileTransferRequest,
        enabled: bool,
    ) -> Result<ProfileTransferReceipt, BindingError> {
        super::service::require(caller)?;
        request.manager = caller.subject.clone();
        request.validate()?;
        self.store
            .transfer_profile_conversation(request, enabled)
            .await
    }
}
