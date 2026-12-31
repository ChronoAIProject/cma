//! Transfer service for deleted profile partitions.
use super::{BindingError, BindingService};
pub use cma_sandbox_domain::binding::transfer_records::{
    ProfileTransferReceipt, ProfileTransferRequest,
};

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
