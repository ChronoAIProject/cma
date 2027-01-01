use cma_sandbox_adapter::provider_model_policy::{provider_http_rejection, ProviderHttpRejection};

use super::ProviderError;

impl From<ProviderError> for crate::AdapterError {
    // formal: blocked — Convert provider response errors to the original Layer 3 error and diagnostic. | Provider reply and std::fmt | Observe HTTP rejection status through provider_http_rejection and preserve the original detail and category. | provider::tests::provider_error_preserves_wire_status_category_and_detail
    fn from(error: ProviderError) -> Self {
        match error {
            ProviderError::Unreachable(detail) => crate::AdapterError::Unavailable(detail),
            ProviderError::Incomplete { pages, page_size } => crate::AdapterError::Unavailable(
                format!("sandbox listing did not end after {pages} pages of {page_size}"),
            ),
            ProviderError::Rejected { status, detail } => match provider_http_rejection(status) {
                ProviderHttpRejection::AtCapacity => crate::AdapterError::AtCapacity(detail),
                ProviderHttpRejection::Unavailable => crate::AdapterError::Unavailable(detail),
                ProviderHttpRejection::Rejected => {
                    crate::AdapterError::Rejected(format!("{status}: {detail}"))
                }
            },
            ProviderError::Malformed(detail) | ProviderError::IdentityMismatch(detail) => {
                crate::AdapterError::Rejected(detail)
            }
            ProviderError::Unsupported(detail) => crate::AdapterError::Unsupported(detail),
        }
    }
}
