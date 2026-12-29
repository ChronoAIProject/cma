use crate::SubjectId;
use async_trait::async_trait;
use cma_access::account_standing::{AccountDeletionError, AccountStanding};

/// An explicitly ungated account source, useful for independent domain fixtures.
pub struct AvailableAccounts;
#[async_trait]
impl AccountStanding for AvailableAccounts {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(false)
    }
}
