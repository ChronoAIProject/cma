//! Payer admission on the existing transaction scope.

use super::TransactionScope;
use crate::store::MongoSandboxStore;
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};

impl TransactionScope<'_> {
    pub(in crate::store) async fn check_fresh_runtime_credit(
        &mut self,
        store: &MongoSandboxStore,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<Result<(), SandboxStoreError>> {
        store
            .check_fresh_runtime_credit(self.session(), parent, preflight)
            .await
    }

    pub(in crate::store) async fn check_parent_credit(
        &mut self,
        store: &MongoSandboxStore,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<Result<(), SandboxStoreError>> {
        store
            .check_parent_credit(self.session(), parent, preflight)
            .await
    }
}
